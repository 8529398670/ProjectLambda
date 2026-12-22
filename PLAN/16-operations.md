# Operations

## The host’s screens

The host has one set of screens for everything outside the apps. Home is at `/`, and the others are under `/_host/`. Each person sees only the ones their role allows. Whatever a screen can do, the host’s API can do too.

| Screen | What it is for | Who sees it |
| --- | --- | --- |
| Home | The apps you can open, with search, tags, stars and sorting | Everyone |
| Needs attention | [Everything that waits for a decision](24-everyday-management.md#needs-attention), with a button to fix each | Admins, each for what they manage |
| My account | Storage used, sessions, devices, passkeys, recovery key, API and connector keys, connected accounts, linked computers (link, rename, pick the default, see jobs, revoke), notifications (which devices and senders, quiet hours, and a test for each), your own keys for services, name and picture, theme, shortcuts | Everyone |
| My sharing | Groups you are in, the view links, send links and drop boxes you made, and your [copies and mirrors](23-copies-and-mirrors.md): offer, accept, see whether each is in step, end | Everyone |
| Jobs and schedules | Your jobs, schedules and triggers: progress, results, run now, pause, cancel. Always-on lambdas: switch on or off, start again, and since when each has been running | Everyone, for their own. Admins see every schedule and trigger in the instance. Always-on lambdas are for instance admins |
| Trash | Deleted docs and files that you may restore | Everyone |
| People | [Invites](24-everyday-management.md#inviting-people), [a page for each person](24-everyday-management.md#a-persons-page), changing [many at once](24-everyday-management.md#many-at-once), remove, duplicate, move, roles, service accounts, who can open each app, and who can use mirrors | Admins. Service accounts need an instance admin. Moving people and switching on mirrors need the owner |
| Collections | Make them, change their settings, remove them | Instance admins, and whoever manages the collection |
| Instance | Limits, secrets, the instance’s keys for services, outgoing webhooks, exports, announcements, [app usage](24-everyday-management.md#app-usage), problem reports, and the errors and activity log of that instance | Instance admins |
| Apps | Set up, change, remove, import and export apps, and see [how much each is used](24-everyday-management.md#app-usage) | The owner |
| Repos and releases | Add repos, see what is live, what failed and what is waiting, roll back, pin and rebuild | The owner |
| Webhooks and services | Incoming webhooks, and the services people can connect to | The owner |
| Logs | Output and errors of every page and lambda, found by request ID | The owner |
| Host | The host’s settings, instances, use of memory and disk, backups, alerts, and [announcements and maintenance](24-everyday-management.md#announcements-and-planned-maintenance) | The owner |

## Local development

One command runs the host on a laptop with a folder of lambdas and pages, using the local process runner and test data. Firecracker needs Linux with KVM, so Macs use the local process or container runner for daily work. Firecracker tests run over SSH on a Linux machine with KVM, whose address is set in the config, in a separate test copy of the host with its own data and with CPU, memory and disk caps, so they cannot disturb the live apps.

- Saving a file reloads the lambda or page.
- One command calls a lambda with sample JSON and prints the envelope and logs.
- `host check` finds mistakes before a push (see [Building apps](22-building-apps.md)).
- The same tests run against the local runner and Firecracker, to catch differences before release.

## Alerts

The host tells the owner when something needs attention, and the admins of an instance when it is about theirs. Where the owner’s alerts go and the limits that set them off are in the host’s `config.yaml`. They use the same senders as [notifications](11-outside-services.md#notifications), and always go in the notification list as well.

- Alerts cover low disk space, a failed backup or restore test, a failed build, a lambda that keeps failing or an always-on one that will not stay up, and a connected service that stopped working. The owner is also told when `host owner-link` is used.
- **Instance admins** get the ones about their own instance: a missing secret, a lambda, schedule or trigger that failed 3 times in a row, an always-on lambda that will not stay up, a service key or outgoing webhook that stopped working, and a person or collection that has used 90% of its storage.
- **Admins** get asks for access, and are told about end dates.
- **The person comes first**: someone whose own schedule fails or whose storage is nearly full is told too.
- **Once for each problem**: an alert is not repeated while the problem lasts. It stays under [Needs attention](24-everyday-management.md#needs-attention) until it is fixed. Each admin picks their senders and can turn kinds of alert off, but not take them off that screen.
- A small check on a different machine watches the host itself, because a host that is down cannot report it. It uses the host’s public address, so it also notices when the tunnel is down. The owner names that machine in the host’s `config.yaml`. Until then, the Host screen says that nothing is watching.

## Removing apps, data and instances

- Removing an app removes only its `config.yaml`. Its pages, lambdas and data stay, because another app may use them.
- Each piece can be removed on its own. Removing a lambda stops its schedules, triggers and webhooks at once, and its always-on copies. Deleted docs and files go to the trash (see [How long things are kept](06-data.md#how-long-things-are-kept)).
- If a lambda or page disappears from its repo, it stops being served, but its data is kept.
- **Removing a collection**: the owner or an instance admin does it. The host first shows how many docs it has and which apps use it. The whole collection goes to the trash for 30 days, with its docs and files, and can be brought back as it was.
- **Removing an instance**: only the owner does it. The host offers a sealed export first, and asks the owner to type the instance’s name. It is switched off at once: nobody can open it, and its schedules, triggers, webhooks and always-on lambdas stop. Its data and keys are kept for 30 days, so the owner can bring it back, and are then deleted for good. Someone who was only in that instance can no longer sign in.
- Removing a person is covered in [Removing a user](05-people-and-permissions.md#removing-a-user).
