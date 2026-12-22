# Operations

## The host’s screens

The host has one set of screens for everything outside the apps. Home is at `/`, and the others are under `/_host/`. Each person sees only the ones their role allows. Whatever a screen can do, the host’s API can do too.

| Screen | What it is for | Who sees it |
| --- | --- | --- |
| Home | The apps you can open, with search, tags, stars and sorting | Everyone |
| My account | Storage used, sessions, devices, passkeys, recovery key, API and connector keys, connected accounts, linked computers (link, rename, pick the default, see jobs, revoke), notifications (which devices and senders, quiet hours, and a test for each), your own keys for services, name and picture, theme, shortcuts | Everyone |
| My sharing | Groups you are in, the view links, send links and drop boxes you made, and your [copies and mirrors](23-copies-and-mirrors.md): offer, accept, see whether each is in step, end | Everyone |
| Jobs and schedules | Your jobs, schedules and triggers: progress, results, run now, pause, cancel. Always-on lambdas: switch on or off, start again, and since when each has been running | Everyone, for their own. Admins see every schedule and trigger in the instance. Always-on lambdas are for instance admins |
| Trash | Deleted docs and files that you may restore | Everyone |
| People | Invite, remove, duplicate, move, roles, service accounts, who can open each app, and who can use mirrors | Admins. Service accounts need an instance admin. Moving people and switching on mirrors need the owner |
| Collections | Make them, change their settings, remove them | Instance admins, and whoever manages the collection |
| Instance | Limits, secrets, the instance’s keys for services, outgoing webhooks, exports, and the activity log of that instance | Instance admins |
| Apps | Set up, change, remove, import and export apps | The owner |
| Repos and releases | Add repos, see what is live, what failed and what is waiting, roll back, pin and rebuild | The owner |
| Webhooks and services | Incoming webhooks, and the services people can connect to | The owner |
| Logs | Output and errors of every page and lambda, found by request ID | The owner |
| Host | The host’s settings, instances, use of memory and disk, backups, alerts and maintenance mode | The owner |

## Local development

One command runs the host on a laptop with a folder of lambdas and pages, using the local process runner and test data. Firecracker needs Linux with KVM, so Macs use the local process or container runner for daily work. Firecracker tests run over SSH on a Linux machine with KVM, whose address is set in the config, in a separate test copy of the host with its own data and with CPU, memory and disk caps, so they cannot disturb the live apps.

- Saving a file reloads the lambda or page.
- One command calls a lambda with sample JSON and prints the envelope and logs.
- `host check` finds mistakes before a push (see [Building apps](22-building-apps.md)).
- The same tests run against the local runner and Firecracker, to catch differences before release.

## Alerts

The host tells the owner when something needs attention. Where alerts go and the limits that set them off are in the host’s `config.yaml`. They use the same senders as [notifications](11-outside-services.md#notifications), and always go in the owner’s list as well.

- Alerts cover low disk space, a failed backup or restore test, a failed build, a lambda that keeps failing or an always-on one that will not stay up, and a connected service that stopped working.
- A small check on a different machine watches the host itself, because a host that is down cannot report it. It uses the host’s public address, so it also notices when the tunnel is down. The owner names that machine in the host’s `config.yaml`. Until then, the Host screen says that nothing is watching.

## Removing apps, data and instances

- Removing an app removes only its `config.yaml`. Its pages, lambdas and data stay, because another app may use them.
- Each piece can be removed on its own. Removing a lambda stops its schedules, triggers and webhooks at once, and its always-on copies. Deleted docs and files go to the trash (see [How long things are kept](06-data.md#how-long-things-are-kept)).
- If a lambda or page disappears from its repo, it stops being served, but its data is kept.
- **Removing a collection**: the owner or an instance admin does it. The host first shows how many docs it has and which apps use it. The whole collection goes to the trash for 30 days, with its docs and files, and can be brought back as it was.
- **Removing an instance**: only the owner does it. The host offers a sealed export first, and asks the owner to type the instance’s name. It is switched off at once: nobody can open it, and its schedules, triggers, webhooks and always-on lambdas stop. Its data and keys are kept for 30 days, so the owner can bring it back, and are then deleted for good. Someone who was only in that instance can no longer sign in.
- Removing a person is covered in [Removing a user](05-people-and-permissions.md#removing-a-user).
