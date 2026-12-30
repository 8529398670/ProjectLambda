# Calls and jobs

## Calls

A lambda takes JSON in and gives JSON out, not the raw HTTP request. The JSON includes a small context: who called and their time zone, the call key, any doc keys passed for this call, and the address of the host. By default it goes in on stdin and comes out on stdout, so any language works.

- **In and out**: stdin is an object with `input` and `context`. Stdout is an object with either `result` or `error`, where an error has a code, a message and, if the lambda wants, an HTTP status. A lambda can therefore refuse bad input with a 400 of its own, and a result is never mistaken for a failure. The fields are listed in [What a lambda gets and gives](steps/1.md#what-a-lambda-gets-and-gives).

- **Reaching the host**: during a call, a lambda uses the host’s verbs by POST to a local address inside the sandbox, with the call key and the same envelope as everyone else (see [Calling contract](05-contract.md#calling-contract)). The address is plain HTTP on 127.0.0.1 on every runner, so a lambda’s code is the same on all of them. On Firecracker, a small program in the VM listens there and carries it to the host over vsock. A WebAssembly lambda has no network, so it uses [functions](18-sandbox.md#how-it-calls-the-host) that take the same JSON. It needs no entry in the allowed hosts list.
- **Progress, logs and streams** use the same address. Anything on stderr also goes to the logs. Stdout is only for the result.
- **Logs have a limit**: each page and lambda can write 10 MB a day in each instance, and all logs together take 1 GB at most. Past either, the oldest lines go first, so a lambda stuck in a loop cannot fill the disk.
- **Warm lambdas** read one line of JSON per call on stdin and write one line back, one call at a time. A warm sandbox that has handled a call serves only that same user, in that same instance, who came in the same way: their signed-in pages share one, and each API key, connector, schedule and trigger has its own. A call with nobody signed in behind it, from a view link, a webhook or a public endpoint, always gets a fresh sandbox, and so does one that carries a doc key. So nothing left in memory reaches anyone else, or a key with fewer rights.
- **Several calls at once**: a sandbox handles one call at a time, so calls that overlap each get their own. The host picks the first of these that it can:
  1. The caller’s own used sandbox, if the lambda is warm, it is idle and the call may reuse it.
  2. A [ready sandbox](18-sandbox.md#keeping-lambdas-warm).
  3. A new one, if the person’s limits and the machine’s memory allow it.
  4. A place in the [fair queue](07-people-and-permissions.md#limits-and-secrets).

  A warm lambda can therefore have several sandboxes for one person, and must not count on the same one next time. Anything it has to remember goes in a doc.

- Anything can call a lambda. Lambdas are not tied to particular docs in config; the caller brings the keys.
- Lambdas can call other lambdas, but only through the host, which checks the key and logs the call. A lambda lists the lambdas it calls in its own `config.yaml`, so a page lists only the ones it calls itself. For each call the host makes a new call key: it reaches only the lambdas on that list and the collections described below, and never a doc or a right that the person behind the call does not have. The two exceptions are secrets and [collections that only lambdas write](09-data.md#collections-that-only-lambdas-write): a lambda can use the ones that list it, whoever calls. A [public endpoint](21-outside-services.md#what-an-endpoint-can-reach) reaches only those that the owner ticked for it as well. A chain never gets more access than whoever started it. Doc keys go further only if the lambda passes them on. A depth limit, 5 by default, stops loops.
- **Its collections**: a lambda lists the collections it uses in its own `config.yaml`, each as `read` or `write`, so a page never has to know what its lambdas touch inside. A call reaches those, and any that its caller could already reach. A general lambda, such as one that turns any doc into a PDF, can therefore list none and work with what it is given.
  - **The person’s rights still decide.** In every one of them the lambda reads and changes only what the person behind the call could.
  - **Tighter keys stay tight.** An API key limited to chosen collections, a view link, a webhook, a public endpoint, a schedule and a trigger reach only their own collections, whatever the lambda lists.
  - The name means the collection of that name in the instance the call runs in. Using one that is neither listed nor reachable by the caller gives 403, and the error names it.
- **Nested calls cannot jam.** A lambda that waits for another one keeps its memory, so on a full machine the two could wait for each other until both fail. Two rules prevent that:
  - A lambda that is only waiting does not count toward its user’s limits. That is also why a job can call another long lambda and wait for it, up to the `max_run` of that one: as a second job it would wait for a place that the first one holds.
  - Part of the sandbox memory is a reserve for nested calls. When the rest is full, one chain at a time uses it, oldest first, so that chain always finishes and frees its memory. A chain can never use more memory than the reserve: a call that would go past it fails at once with its own error code.
- Explicit calls from UI pages are the main path, to keep logic deterministic and declarative. Doc-change triggers are an opt-in option, not something to rest on (see [Schedules and triggers](#schedules-and-triggers)).
- **Locks**: a lock always expires, after 30 seconds by default, and the lambda can renew it while it works. The host releases it when the call ends for any reason, including a crash. Each lock comes with a number that goes up every time it is taken. A doc write can carry that number, and the host refuses it with 409 if someone else has taken the lock since, so a slow lambda cannot overwrite newer work.
- On failure or timeout, the default is to return the error. Retries and timeout are set in `config.yaml`. Retries reuse the call’s idempotency key, so a call that finished is not run again. A call that crashed partway may run again, so lambdas with outside effects must handle a repeat.
- **Undo**: the doc changes a call makes belong to the action of the person who started it, and the host can undo them. A lambda with outside effects can name another lambda that undoes them (see [Actions by lambdas](12-undo-and-history.md#actions-by-lambdas)).
- **Offline**: a call fails at once when there is no connection, unless the page marked it to run later (see [Working offline](13-offline.md#working-offline)).
- **On the person’s computer**: a lambda with `runs_on: computer` runs there for whoever linked it. A `call` fails at once with `computer_offline` if the computer cannot be reached, and a `start` waits for it (see [When the computer is off](20-on-your-computer.md#when-the-computer-is-off)). A person with no linked computer gets `no_computer`, and the page can offer to link one.
- Big files do not go in the JSON. The caller uploads first through the files verbs (start, send, finish) and passes the lambda a file ID. Storage behind the files verbs is swappable.

## Long jobs

A call that waits for its result gets 100 seconds at most (see [Reaching the host](03-routes-and-addresses.md#reaching-the-host)). Anything longer runs as a job: the caller gets a job ID right away, and the job keeps going after the page is closed.

- **Maximum run time**: 15 minutes by default. A lambda’s `config.yaml` can ask for more, up to a cap the owner sets (24 hours by default).
- **Saving its place**: a job can save a small JSON note as it works, such as “page 340 of 900”. If the job has to start again, it gets its last note with the input and carries on from there.
- **Restarts do not lose jobs**: before an update, the host asks each job to stop and gives it 30 seconds to save its place. After the update, or a crash, it starts the job again under the same job ID. A job that saves no notes starts from the beginning, so it must handle a repeat.
- **A full disk does not lose jobs either**: one that cannot be saved as running goes back in the line, and the jobs of that instance wait until something can be saved. The host tries that every 10 seconds. The end of a job, and what it calls back, is kept in memory until then. The host also starts on a full disk.
- **One without a sandbox rests**: if none can be started, the job waits in the line again after 10 seconds, 12 times at most, and others go first meanwhile. One that needs more memory than there is fails at once.
- **With an API key**, the lambda that is called back has to be of the same app as the one that runs, because it gets what that app has.
- **Keyed calls are the exception**, because their input and keys are never written to disk. An update gives them the same 30 seconds and then ends them with `keys_lost`, and so does a crash. The page says that the job has to be started again. A longer wait would keep every app down for one job, because the host is one program.
- **Big jobs split well**: an import of 900 items can be one job that starts a small call for each. They run side by side in the fair queue, and only the ones that fail are tried again.
- **Progress**: a page can show how far a job is, show its log and cancel it. After a lost connection it gets the output it missed (see [Coming back](13-offline.md#coming-back)).
- **Finding a job again**: a person can list their own jobs, running and finished, for as long as the results are kept, and a page can ask for the ones of a certain doc. A page that was closed can pick up a result later, also in another browser. A job is seen only by the person it runs for, in the app and instance where it was started. A keyed job has no saved log to show (see [Doc keys in lambda calls](10-encryption.md#doc-keys-in-lambda-calls)), and its result opens only in a browser of that person.
- **A job always ends.** A lambda that has to check something every minute or less often is a [schedule](#schedules-and-triggers). One that checks more often, or keeps a connection open, is [always on](#always-on-lambdas).

## Schedules and triggers

A schedule runs a lambda at set times. A trigger runs one when a doc changes, or when a file appears on a linked computer. Nobody is at the screen for either, so both follow the same rules:

- **Whose rights**: each one belongs to one instance and acts for the person who made it. It pauses if that person is removed, or can no longer open an app that has the lambda.
- **What it can reach**: only the collections chosen when it was made, where the ones the lambda lists are already ticked, and never an end-to-end doc that already exists, though it can be allowed to [add new ones](21-outside-services.md#adding-to-end-to-end-collections), unless [host escrow](10-encryption.md#host-escrow) is on or the run is on the person’s own computer and that computer is [approved for them](20-on-your-computer.md#end-to-end-docs).
- **Its key**: the host makes one for it, and the key never leaves the host.
- **Managing them**: each person can make, list, run now, pause, change and delete their own, on the host’s screen or from a page. An admin sees all of them in the instance.

**Schedules**

- **When**: a repeating time, such as every weekday at 9, or one set time, such as a reminder. The most often is once a minute; anything faster is an [always-on lambda](#always-on-lambdas). A repeating time is saved in the standard five-field cron format (`0 9 * * 1-5`), and one set time as an RFC 3339 date. The host’s screen has a plain picker, so nobody has to write either by hand.
- **Time zone**: each schedule has one, which starts as its maker’s own. It is saved by its standard (IANA) name, such as `America/New_York`. 9:00 stays 9:00 when the clocks change. A time that the change skips runs right after it, and a time that comes twice runs once. One for every hour, or more often, simply goes on through both.
- **Overlaps and misses**: if the last run is still going, the next one is skipped. If the host was down, a missed run happens once when it is back.
- **Made by a lambda**: a lambda can make a schedule for the person who called it, such as “remind me at 5”, and give it the input to run with. The call’s context has the person’s time zone, so 5 means their 5. It can then list, change or delete the ones it made. The schedule can run only that lambda or one on its list, and reach only collections that this call could. It belongs to the person, who sees it with their others. Only a call that a signed-in person or their API key started can do this, so a schedule, trigger or webhook can never make more schedules. Deleting a schedule stops no run that has begun.
- **Made with an API key**: it ends with that key, as everything of the key does. It then shows as paused, and starts again once it is saved by the person or with another key.

**Triggers**

- **What sets one off**: a doc being made, changed or deleted in one collection, or a new entry in a drop box there. It can match only on the routing metadata, such as the owner, never on what is in the doc.
- **Only what its maker can read**: a change to a doc that its maker cannot read does not set it off.
- **What the lambda gets**: the doc’s ID, its revision, what happened, and whether it was an undo or redo. It reads the doc itself if it needs to.
- **Quick changes are joined**: several changes to one doc in a few seconds start one run, with the newest revision.
- **Repeats**: after a crash the same change can start a run twice, so the lambda must handle a repeat.
- **No loops**: a trigger is not set off by a change that its own run made. The depth limit on calls stops longer loops, such as two triggers setting each other off.
- **Files on a linked computer**: a trigger can also watch a folder that the person approved for its lambda, which has to run on that computer. It starts a run when a file is new or changed and has stopped growing, and gives the lambda the file’s name inside the folder. Files that appeared while the helper was off count when it is back (see [What it can touch](20-on-your-computer.md#what-it-can-touch)).

## Always-on lambdas

Some work never ends: reading a live feed every few seconds, playing as a bot, or keeping a connection open to another service. A lambda with `run: always` in its `config.yaml` stays running, and the host keeps it that way.

- **Switching it on**: importing it starts nothing. An instance admin switches it on for their instance on the Jobs and schedules screen, and picks the collections it can reach. The ones it lists are already ticked.
- **One copy per instance.** Two copies never run together, so it needs no lock against itself.
- **Whose rights**: it acts for the person who switched it on, like a schedule, and pauses if that person is removed or its collection is deleted for good. To work for everyone in the instance, it writes a [collection that only lambdas write](09-data.md#collections-that-only-lambdas-write), and people’s own settings for it go there too, through a normal lambda.
- **Talking to it**: it takes no calls. A page or lambda writes a doc or sends a message on a channel, and the always-on lambda watches for it. It is the only kind of lambda that can use `watch` and listen on a channel. It can call other lambdas as usual.
- **What it is given**: one line of JSON when it starts, with the same context as a call and its last note. It keeps its place with the same small note as a [job](#long-jobs). The host renews its call key while it runs.
- **Is it alive**: it says so with the `still alive` verb at least once a minute. One that goes quiet is stopped and started again.
- **If it stops**, for any reason, the host starts it again after 1 second, then waits twice as long each time, up to 5 minutes. Ten minutes without a failure resets the wait. After 5 failures in a row the owner is told, and the host keeps trying.
- **New versions**: the health check runs it in the [test instance](07-people-and-permissions.md#the-test-instance) for 30 seconds, and it passes if it says it is alive and does not stop. Then the old copy gets 30 seconds to save its note, stops, and the new one starts from that note. A monthly rebuild and a host update do the same.
- **Memory and CPU**: it holds its memory all the time. The host’s `config.yaml` sets how many can be on and how much memory they share, and that part is never taken away when the machine is busy. Switching on one that does not fit is refused.
- **Connections out**: HTTP, HTTPS and WebSocket, only to its `allowed_hosts`. Each reconnection is the lambda’s own job.
- **Logs** have the same limits as for [any lambda](#calls).
- **Live readings** that change every few seconds belong in a [throwaway collection](09-data.md#throwaway-data), or their old copies fill the disk.
- **Undo**: each change it makes is an action of its own, as for a schedule. Ctrl+Z never reaches it.
- **Limits**: it can never open an end-to-end doc, though it can be allowed to [add new ones](21-outside-services.md#adding-to-end-to-end-collections), unless [host escrow](10-encryption.md#host-escrow) is on. It cannot be combined with `runs_on: computer`.
