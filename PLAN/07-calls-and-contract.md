# Calls and contract

## Calls

A lambda takes JSON in and gives JSON out, not the raw HTTP request. The JSON includes a small context: who called, the call key, any doc keys passed for this call, and the address of the host. By default it goes in on stdin and comes out on stdout, so any language works.

- **Reaching the host**: during a call, a lambda uses the host’s verbs by POST to a local address inside the sandbox, with the call key and the same envelope as everyone else (see [Calling contract](#calling-contract)). The runner carries it to the host: vsock on Firecracker, a local socket on other runners. It needs no entry in the allowed hosts list.
- **Progress, logs and streams** use the same address. Anything on stderr also goes to the logs. Stdout is only for the result.
- **Warm lambdas** read one line of JSON per call on stdin and write one line back, one call at a time. A warm sandbox that has handled a call serves only that same user, in that same instance, so nothing left in memory reaches anyone else. A call that carries a doc key always gets a fresh sandbox, so the key never outlives the call.

- Anything can call a lambda. Lambdas are not tied to particular docs in config; the caller brings the keys.
- Lambdas can call other lambdas, but only through the host, which checks the key and logs the call. A lambda lists the lambdas it calls in its own `config.yaml`, so a page lists only the ones it calls itself. For each call the host makes a new call key: it reaches only the lambdas on that list, and never more docs or rights than the caller had. The one exception is lambda-only docs, such as secrets: a lambda opens the ones that list it, whoever calls. A chain never gets more access than whoever started it. Doc keys go further only if the lambda passes them on. A depth limit stops loops.
- Explicit calls from UI pages are the main path, to keep logic deterministic and declarative. Doc-change triggers (match on plaintext metadata only) are an opt-in option, not something to rest on.
- Scheduled runs have their own API key.
- **Locks**: a lock always expires, after 30 seconds by default, and the lambda can renew it while it works. The host releases it when the call ends for any reason, including a crash. Each lock comes with a number that goes up every time it is taken. A doc write can carry that number, and the host refuses it with 409 if someone else has taken the lock since, so a slow lambda cannot overwrite newer work.
- On failure or timeout, the default is to return the error. Retries and timeout are set in `config.yaml`. Retries reuse the call’s idempotency key, so a call that finished is not run again. A call that crashed partway may run again, so lambdas with outside effects must handle a repeat.
- Big files do not go in the JSON. The caller uploads first through the files verbs (start, send, finish) and passes the lambda a file ID. Storage behind the files verbs is swappable.

### Long jobs

A call that waits for its result gets 100 seconds at most (see [Reaching the host](03-routes-and-pages.md#reaching-the-host)). Anything longer runs as a job: the caller gets a job ID right away, and the job keeps going after the page is closed.

- **Maximum run time**: 15 minutes by default. A lambda’s `config.yaml` can ask for more, up to a cap the owner sets (24 hours by default).
- **Saving its place**: a job can save a small JSON note as it works, such as “page 340 of 900”. If the job has to start again, it gets its last note with the input and carries on from there.
- **Restarts do not lose jobs**: before an update, the host asks each job to stop and gives it 30 seconds to save its place. After the update, or a crash, it starts the job again under the same job ID. A job that saves no notes starts from the beginning, so it must handle a repeat.
- **Keyed calls are the exception**, because their input and keys are never written to disk. An update waits up to 10 minutes for them by default, then ends them with an error. A crash does the same.
- **Big jobs split well**: an import of 900 items can be one job that starts a small call for each. They run side by side in the fair queue, and only the ones that fail are tried again.
- **Progress**: a page can show how far a job is, show its log and cancel it.
- **Nothing runs forever**: a lambda that has to keep checking something is a schedule, as often as once a minute. If the last run is still going, the next one is skipped. If the host was down, a missed run happens once when it is back.

### Incoming webhooks

Outside services such as Stripe send their own request format and cannot hold a host key. A lambda can be given a hook address for them.

- The lambda’s owner makes the hook on the host. Its address has a long random ID, and can be replaced or turned off at any time.
- The host turns the request into a normal call: the JSON input holds the method, headers, query and the exact raw body (base64), because signatures are checked against the exact bytes.
- **The lambda checks the service’s signature first**, using its own secret, and stops if it is wrong. The address alone proves nothing. The host has no per-service logic.
- The call runs with a hook key. It acts for the user who made the hook, but reaches only the collections chosen when the hook was made. It can never open an end-to-end doc.
- By default the host saves the call as an async job and answers 200 right away, because most services give up after a few seconds. A hook can be set to wait instead, and then the lambda chooses the status and body. Some services need that for a setup check.
- If the call cannot be queued, the host answers 429 or 503 so the service tries again. Services also send the same event twice at times, so the lambda must use the event’s ID to skip repeats.
- Each hook has its own rate limit and size limit.

### Connected accounts

A person can connect an outside account, such as Google, Microsoft or Spotify, and lambdas can then use it for them. The host does this once, for every app, with OAuth 2.0, the sign-in standard these services share.

- **Adding a service**: the owner adds it on the host with its name, sign-in and token addresses, client ID and client secret. No service is built into the code.
- **Connecting**: a page asks, the host sends the person to the service to approve it, and the host takes the answer at one fixed address of its own. Each service needs only that one return address, whatever the number of apps. The person then lands back on the page they came from.
- **Renewing**: the host keeps the long-lived token, renews it, and saves the new one when the service changes it. It is a host-only secret, sealed with a subkey of the instance root key, and no page or lambda ever gets it.
- **Using it**: a lambda lists the service and the access it needs in its `config.yaml`. During a call it asks the host and gets a short-lived token, only for the person who started the call. A scheduled run uses the account of the person who made the schedule.
- **Disconnecting**: each person sees their connected accounts and what uses them, and can disconnect one at any time. If a service stops accepting a token, the host asks the person to connect again.

### Notifications

An app sends a notification with one verb, `notify`: a title, a text, and optionally a link and an urgency, to a person or a group. How it reaches them is a swappable sender, and every sender is optional.

- **Senders**: iPB, Pushover, and later a native app. iPB accepts Pushover’s request format, so one piece of code serves both, with a different address.
- **Setting up**: the owner adds senders in the top-level `config.yaml`. Each person picks which ones they use, adds their own key, and can mute any app.
- **No sender set up**: `notify` says which senders it reached, which can be none, and the app carries on.
- **End-to-end docs**: a notification passes through the host and the sender, so for an end-to-end doc it can say that something changed, but never what.
- The host’s own alerts use the same senders (see [Alerts](10-operations.md#alerts)).

### Claude connectors

Each app has its own connector for Claude (MCP), at `/_host/mcp` on the app’s address. It holds only that app’s tools, so the list stays short.

- **Lambda tools**: one for each lambda in the app’s list, made from its `describe`.
- **Doc tools**: the doc verbs, for the collections the app’s pages use. An app that saves docs straight from its pages works in Claude with no extra code.
- **Rights**: a tool can do only what the person who connected it can do.
- **End-to-end docs** cannot be read this way, because a connector has no device key.

## Interface verbs

The host has one fixed set of verbs, like the sandbox runner, and no API versions. The set is worked out in full now, so pages and lambdas never need an update when the host changes inside.

| Side | Group | Verbs |
| --- | --- | --- |
| Anyone → lambda | Calls | call (wait for the result), start (get a job ID now), status, result, cancel, stream, describe (what the lambda takes and returns), list my running jobs |
| Lambda → host | Docs | every doc verb in [Data without versions](05-data-and-encryption.md#data-without-versions), except undo |
| Lambda → host | Files | put (a small file in one request), upload in pieces (start, send, finish), get (with byte ranges), list, delete, restore |
| Lambda → host | Other | call a lambda, get a secret, get a token for a connected account, notify, log, report progress, save its place in a job, send a stream chunk, who called me, was I cancelled, publish to a channel, take, renew and release a lock |
| UI page → host | Session and auth | who am I (user, groups, instance), sign out, can I (permission check), invite by sign-in link, switch instance or group; the session key refreshes by itself |
| UI page → host | Lambdas | the same call verbs as above, limited to the page’s `config.yaml`; schedule a run |
| UI page → host | Docs | every doc verb in [Data without versions](05-data-and-encryption.md#data-without-versions) |
| UI page → host | Files | the same file verbs as a lambda. An upload in pieces can resume, and byte ranges allow lazy loading |
| UI page → host | Keys | encrypt and decrypt a doc in the browser; the key frame unwraps its key locally and never gives it to the page. It goes to the host only for a lambda call that needs it |
| UI page → host | Sharing | share, unshare, list who has access, look up users and groups |
| UI page → host | Groups | make, rename, delete, list mine, add and remove people, set what each may do, leave |
| UI page → host | Connected accounts | connect, list mine, disconnect |
| UI page → host | Live | watch a doc, a query or a collection, listen and publish on a channel, presence |
| UI page → host | Notifications | notify, read and change my own notification choices |
| UI page → host | Page | read its own config, deep link to another app’s page, report errors to the host logs |

A UI page is plain files that use these verbs through the host’s client library. The host does not pin a page to any UI framework.

There is one kind of file, whatever its size. A small one goes up in a single request, and a bigger one in pieces.

### Live updates and channels

- **Watching**: a page can watch one doc, a query or a whole collection, and gets each change as it happens, so a screen with many docs needs only one watch. It only hears about docs the person can read. For end-to-end docs the host sends the sealed change, and the key frame opens it and applies the query.
- **Channels** carry short messages that are not saved, such as who is typing. Each channel belongs to a doc or a group. Whoever can read that doc, or is in that group, can listen. Whoever can write to it can publish. No channel is open to everyone.
- **Presence** (who is here now) follows the same rule.
- On an end-to-end doc, the key frame seals channel messages with the doc’s key, so the host cannot read them.
- After a lost connection, a page picks up from the last change it saw. If too much time has passed, it is told to load again.

## Calling contract

The wire format is the contract, not the client library. Every verb is one POST to the host with a JSON body (a lambda call names the lambda), and every answer comes back in the same envelope. There are three exceptions:

- **File downloads and range reads**: a GET with the standard HTTP Range header, answered with raw bytes.
- **File upload pieces**: a POST with the piece as raw bytes, and the upload ID and piece number in headers. Starting and finishing an upload are normal JSON verbs, and every answer uses the envelope.
- **Incoming webhooks**: the request and answer follow the outside service’s format (see [Incoming webhooks](#incoming-webhooks)).

Rules for every other call:

- A page names a lambda by the alias in its `config.yaml`, never by UUID or URL. The lambda behind a name can move or be replaced, and the page does not change.
- The envelope holds one of three things: a result, a job ID (async), or an error with a code, a message and a `source` field (`host` or `lambda`) that says which side broke.
- Any HTTP status code can come back, with its meaning from the HTTP spec. Calls stay POST; the codes carry the meaning. The table lists the common ones, not a closed set.

| HTTP code | Meaning |
| --- | --- |
| 200 | OK, result in the body |
| 202 | Accepted, job ID in the body (async) |
| 400 | Bad input |
| 401 | Not signed in, or the key has expired |
| 403 | Not allowed |
| 404 | Not found |
| 409 | Edit clash: the doc changed since the caller read it |
| 410 | Gone: the job’s result has expired |
| 413 | Too big |
| 429 | Too busy, with `Retry-After` |
| 500 | Failed (`source` says host or lambda) |
| 503 | Maintenance mode or a sandbox is not available, with `Retry-After` |
| 504 | Timed out |

### Rules that keep it at one version

- Both sides ignore fields they do not know. New fields can be added at any time.
- Fields are never renamed, removed, or given a new meaning.
- The host describes itself: one call lists its verbs, limits and features, so a client can check before it uses one.
- `describe` states a lambda’s input and output as JSON Schema, the standard format for describing JSON. The schema is optional and sits in the lambda’s `config.yaml`, so the host answers `describe` without running the lambda. When a lambda has one, the host checks input against it before the call and answers 400 on a mismatch; with none, there is no check. The API docs and MCP tools are made from the same schema.

### On every call

- **Request ID**: every call carries one, and it follows nested lambda calls, so one action can be traced end to end in the logs.
- **Idempotency key**: optional on any call that changes something. A retry with the same key returns the first result if the call finished.
- **Deadline**: the caller can set one. The host passes it, less the time used, to nested calls.
- **Cancel**: a cancel passes down to every nested call.
- **Callback**: an async start can name a callback (a lambda or a signed webhook) that the host calls when the job finishes.
- **Conditional writes**: a doc write can carry the revision it was based on (if-match). If the doc changed since, the write fails with 409.
- **Lists**: every list uses one cursor shape: a page of items plus a `next` cursor, empty at the end.
- **Streams**: every stream uses one format (server-sent events), with the same envelope on each event.
