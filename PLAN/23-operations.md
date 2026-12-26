# Operations

## Setting up the host

This happens once, on a new machine. A restore onto a new machine starts from the saved keys instead (see [Restoring](15-backups-and-exports.md#restoring)).

1. **Address**: the owner adds the route to the Cloudflare tunnel, writes the address in the host’s `config.yaml`, and starts the host. Without an address it does not start, and says what is missing.
2. **First start**: the host makes `secret.key`, its own database and the [test instance](07-people-and-permissions.md#the-test-instance). Until there is an owner, every address shows only that the host is not set up yet.
3. **The owner**: `host owner-link` on the machine prints a sign-in link, with the fingerprint of the host’s public key in it, and whoever opens it becomes the owner. Nobody can claim a new host over the web.
4. **The setup page** asks for the owner’s name, makes the [owner key](10-encryption.md#the-owner-key) with a recovery key to print and, if wanted, a passkey, has the host’s keys saved (see below), shows the [overall pick](10-encryption.md#the-overall-pick) with Balanced chosen, and makes the first instance from a name. A passkey can also be added later, because the recovery key alone gets everything back. The host opens for apps and other people only when all of this is done.
5. **What is left** waits under [Needs attention](08-everyday-management.md#needs-attention): the first repo and app, a first backup, the machine for the restore test, and the machine that watches the host.

### Saving the keys

The backups are useless without `secret.key` and the key that opens them, so the setup page does not go on until both are saved.

- The owner runs `host save-keys` over SSH, from the computer that will keep the keys, and sends what it prints to a file there. It prints `secret.key` and the private half of a new backup key. The host keeps only the public half, and never writes the private one to its disk.
- The last line is a short code. The owner types it on the setup page, which shows that the file arrived. The keys themselves never go through a browser or Cloudflare.
- The first [restore test](15-backups-and-exports.md#backups-and-recovery) then proves that the saved keys work.
- Running it again makes a new backup key for the backups from then on. Older backups still need the older file, so it is kept until the last of them is gone.

### Changing secret.key

If someone may have seen `secret.key`, the owner replaces it with `host new-secret-key` on the machine. It works like the key change in the webserver template:

- The host is closed while it runs. It seals its own records, each instance’s database and the host wrap of every host-readable doc again under the new key. Docs and files keep their own keys, so their contents are not touched. If it is interrupted, running it again finishes it.
- Everyone signs in again afterwards. End-to-end docs are not affected, because the host has no key to them. With [host escrow](10-encryption.md#host-escrow) on, its wraps of their keys are sealed again too.
- The old key is kept beside the new one, because every backup made before still needs it. The owner then saves the keys again, and Needs attention shows it until that is done.
- It does not change the keys for outside services in the `config.yaml` files. If someone may have seen those too, they are replaced at each service.

## The host’s screens

The host has one set of screens for everything outside the apps. Home is at `/`, and the others are under `/_host/`. Each person sees only the ones their role allows. Whatever a screen can do, the host’s API can do too. The exceptions are what takes a device’s signature, and anything that makes something public. A screen for settings or keys edits the `config.yaml` they are in, so there is only one copy.

| Screen | What it is for | Who sees it |
| --- | --- | --- |
| Home | The apps you can open, with search, tags, stars and sorting | Everyone |
| Needs attention | [Everything that waits for a decision](08-everyday-management.md#needs-attention), with a button to fix each | Admins, each for what they manage |
| My account | Storage used, [add to home screen](06-sign-in.md#on-the-home-screen), sessions, devices, passkeys, recovery key, API, connector and client keys, connected accounts, linked computers (link, rename, pick the default, see jobs, revoke), notifications (which devices and senders, quiet hours, and a test for each), your own keys for services, name and picture, theme, shortcuts | Everyone |
| My sharing | Groups you are in, the view links, send links and drop boxes you made, and your [copies and mirrors](14-copies-and-mirrors.md): offer, accept, see whether each is in step, end | Everyone |
| Jobs and schedules | Your jobs, schedules and triggers: progress, results, run now, pause, cancel. Always-on lambdas: switch on or off, start again, and since when each has been running | Everyone, for their own. Admins see every schedule and trigger in the instance. Always-on lambdas are for instance admins |
| Trash | Deleted docs and files that you may restore | Everyone |
| People | The [owner’s own accounts](07-people-and-permissions.md#the-owners-own-accounts), [invites](08-everyday-management.md#inviting-people), [a page for each person](08-everyday-management.md#a-persons-page), changing [many at once](08-everyday-management.md#many-at-once), remove, duplicate, move, [merge](14-copies-and-mirrors.md#merging), roles, service accounts, who can open each app, and who can use mirrors | Admins. Service accounts need an instance admin. Moving and merging people and switching on mirrors need the owner |
| Collections | Make them, change their settings, remove them. [Datasets](09-data.md#datasets) are here too: their size, when they were built, build now, remove | Instance admins, and whoever manages the collection. Datasets that every instance shares need the owner |
| Instance | Limits, secrets, the instance’s keys for services, outgoing webhooks, exports, announcements, [app usage](08-everyday-management.md#app-usage), problem reports, and the errors and activity log of that instance | Instance admins |
| Apps | Set up, change, remove, import and export apps, and see [how much each is used](08-everyday-management.md#app-usage) | The owner |
| Repos and releases | Add repos, see what is live, what failed and what is waiting, roll back, pin and rebuild | The owner |
| Webhooks and services | Incoming webhooks, and the services people can connect to | The owner |
| Public | Every [public site](21-outside-services.md#public-sites) and [public endpoint](21-outside-services.md#public-endpoints) in one list: its address, what it can reach, its last update and versions, how busy it is, and the switches that turn off one, every endpoint, or everything | The owner. Instance admins see the sites of their instance, and can go back to a version or turn one off |
| Logs | Output and errors of every page and lambda, found by request ID, and [where slow lambdas spend their time](#slow-lambdas) | The owner |
| Security | The [overall pick](10-encryption.md#the-overall-pick), its details, and the instances and people that differ | The owner |
| Host | The host’s settings, instances and their [links](07-people-and-permissions.md#linked-instances), use of memory and disk, backups, alerts, and [announcements and maintenance](08-everyday-management.md#announcements-and-planned-maintenance) | The owner |

## Alerts

The host tells the owner when something needs attention, and the admins of an instance when it is about theirs. Where the owner’s alerts go and the limits that set them off are in the host’s `config.yaml`. They use the same senders as [notifications](21-outside-services.md#notifications), and always go in the notification list as well.

- Alerts cover low disk space, a failed backup or restore test, a failed build, a lambda that keeps failing or an always-on one that will not stay up, and a connected service that stopped working. The owner is also told when `host owner-link` is used.
- **Instance admins** get the ones about their own instance: a missing secret, a lambda, schedule or trigger that failed 3 times in a row, an always-on lambda that will not stay up, a service key or outgoing webhook that stopped working, and a person or collection that has used 90% of its storage.
- **Admins** get asks for access, and are told about end dates.
- **The person comes first**: someone whose own schedule fails or whose storage is nearly full is told too.
- **Once for each problem**: an alert is not repeated while the problem lasts. It stays under [Needs attention](08-everyday-management.md#needs-attention) until it is fixed. Each admin picks their senders and can turn kinds of alert off, but not take them off that screen.
- A small check on a different machine watches the host itself, because a host that is down cannot report it. It uses the host’s public address, so it also notices when the tunnel is down. The owner names that machine in the host’s `config.yaml`. Until then, the Host screen says that nothing is watching.

## Slow lambdas

For every call the host notes how long it waited in the queue, how long its sandbox took to start, how long the lambda ran, and how much of that it spent waiting for other lambdas. The Logs screen shows the usual and the slow case of each for every lambda, so it is clear where the time goes. They are only times, so calls with doc keys are counted too.

When a lambda had at least 100 calls in 7 days and usually takes longer than 300 ms, the screen says what would help most:

| Where most of the time goes | What the screen suggests |
| --- | --- |
| Starting sandboxes | `ready: always`, or `run: warm` if its calls carry no doc keys |
| Many calls from one page close together | Send them as one call, or [combine the lambdas](22-building-apps.md#one-lambda-or-several), with their names |
| Waiting for other lambdas | Move the small ones into shared code, or combine them, with their names |
| Waiting in the queue | More memory for sandboxes or a higher limit. Combining is not the answer here |
| Its own code | The lambda itself is slow, so the fix is in its code |

- If the lambdas it names have different secrets, outside sites or collections, it lists what each would gain by being combined.
- It is a suggestion and not an alert, and nothing changes by itself. The owner can dismiss it for that lambda.
- The daily times are kept as long as the [app usage counts](08-everyday-management.md#app-usage).

## Removing apps, data and instances

- Removing an app removes only its `config.yaml`. Its pages, lambdas and data stay, because another app may use them.
- Each piece can be removed on its own. Removing a lambda stops its schedules, triggers and webhooks at once, and its always-on copies. Deleted docs and files go to the trash (see [How long things are kept](09-data.md#how-long-things-are-kept)).
- If a lambda or page disappears from its repo, it stops being served, but its data is kept.
- **Public sites and endpoints** go offline at once when their app, or the instance they are for, is removed. If only the lambda is gone, its endpoints stop, and a site stays up as it is with nobody to update it.
- **Removing a collection**: the owner or an instance admin does it. The host first shows how many docs it has and which apps use it. The whole collection goes to the trash for 30 days, with its docs and files, and can be brought back as it was.
- **Removing an instance**: only the owner does it. The host offers a sealed export first, and asks the owner to type the instance’s name. It is switched off at once: nobody can open it, and its schedules, triggers, webhooks and always-on lambdas stop. Its data and keys are kept for 30 days, so the owner can bring it back, and are then deleted for good. Someone who was only in that instance can no longer sign in.
- Removing a person is covered in [Removing a user](07-people-and-permissions.md#removing-a-user).
