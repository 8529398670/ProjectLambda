# People and permissions

The host is for many people, and managing them is built into its main interface, not a separate project portal. Users and sign-in links come from the go-webserver template.

## Instances and groups

- **Instance**: one set of people with their own walled-off data, such as a lab or a family. Each has its own database and its own key (see [Key hierarchy](07-encryption.md#key-hierarchy-and-instances)).
- **Group**: some of the people inside one instance, who share docs or an app.
- **An app is set up once, for the whole host.** Its pages and lambdas are never copied, and nothing runs until someone uses it. The app’s `config.yaml` lists the instances that have it.
- **Data stays apart.** In each instance the app has its own docs, files, secrets and schedules. A collection named `cards` in the lab and one named `cards` in the family are two collections. Nothing from one shows up in the other, and nothing can be shared across. To work with someone from another instance, add them to this one, where their same sign-in works, or send them a view link.
- **Giving an app to an instance**: the host lists the collections that the app’s pages name and the instance does not have yet. The owner or an instance admin makes them with one click.
- **People in more than one**: a person has one account and signs in once. The page shows which instance is open, and they can switch. A link to a doc opens in the instance that doc is in.

People can be moved from one instance to another.

### The test instance

One instance is built in, for the host’s own checks. It has one test user, no real people, and its own docs and secrets.

- **What runs there**: the [health check](09-runtimes-and-updates.md#safe-releases) of every new version, and the check after a [host update](09-runtimes-and-updates.md#updating-the-host). Neither ever touches anyone’s real data.
- **Every app is in it** without being listed, and the collections that its pages name are made there by themselves.
- **Secrets**: the owner enters test values for the lambdas that need them. A lambda with a secret missing there gets only the start check, and the owner is told.
- **Clearing up**: the host deletes the docs that a check made. Docs that the owner puts there stay, so a sample input can use them.

## Roles

A person has one role in each instance. Each role can do everything the one above it in this table can.

| Role | What it can do |
| --- | --- |
| Viewer | Open apps and read what is shared with them. Changes nothing |
| User | Make, change and share docs. Make groups, and their own API keys, schedules and triggers |
| Admin | Invite and remove people. Choose who can open each app in the instance |
| Instance admin | Make and manage collections, enter secrets, and set the limits and settings of the instance |
| Owner | Everything, in every instance. Only the owner adds repos, makes and removes instances, sets up apps, gives them addresses and instances, and changes the host’s `config.yaml` |

**Service accounts**: an instance admin can make an account that is not a person, for a script or another machine. It belongs to one instance, so it stays when whoever made it leaves. It has a role like anyone else, never above its maker’s and never owner. Nobody can sign in as it, and it works only through its API keys. It has no device, so it cannot open end-to-end docs.

No role gives the right to read someone else’s docs. The owner can still read host-readable docs, because the owner holds the host’s keys (see [Threat model](04-sign-in-and-threats.md#threat-model)).

## Who can open an app

- **Everyone in the instance** can open the apps it has, by default.
- **Limiting one**: an admin can limit an app to chosen groups, or switch off one person. Admins can always open it. Switching someone off ends their sessions in that app at once.
- **Lambdas follow the apps**: a person can call a lambda if it belongs to an app they can open, either because the app lists it or because one of the app’s pages does. A lambda that is in no app can be called only by the owner.
- **Docs are separate**: opening an app does not show anyone’s docs. Each doc’s own sharing decides that (see [Access and sharing](08-access-and-sharing.md#access-modes)).
- **API keys** act for the person who made them, with the same rules. A key can also be limited to chosen lambdas and collections, and it stops when that person is removed.

## Limits and secrets

- Each user has limits (memory, running lambdas, storage). The owner or instance admin sets the defaults. A `config.yaml` can ask for more, but never past the user’s cap.
- CPU, disk, call rate and job queue length are capped too. When the machine is full, calls wait in a fair queue per user, then get 429, so one busy app cannot starve the rest. A lambda called by another lambda does not wait behind it (see [Calls](10-calls-and-jobs.md#calls)).
- Secrets (API keys and the like) use the lambda-only mode: host-readable, each with its own key, opened only by the lambdas listed. Each instance has its own.
- **Which secrets are needed**: a lambda lists their names, never their values, in its `config.yaml`. The host shows the instance admin which ones are still missing, and the admin enters each value and confirms which lambdas may open it. Listing a name does not give access by itself.
- Logs and output are kept by the host and viewable there (see [How long things are kept](06-data.md#how-long-things-are-kept)).

## Removing a user

Their access ends at once. Their sessions, devices and running jobs stop, and every group they were in gets a new key (see [Key hierarchy](07-encryption.md#key-hierarchy-and-instances)). The host then lists everything they own, with the apps that use it, and an admin decides:

| What they own | What happens |
| --- | --- |
| Docs and files | Passed to another user, or to the trash. An end-to-end doc can only be passed on by a device that can open it, or by the host when host escrow is on |
| Collections and groups they manage | Management passes to another user, or to the instance admin if nobody is chosen. The docs inside follow the first row |
| Connected accounts | Disconnected, and their tokens deleted |
| Schedules and triggers | Paused at once, because they run with that user’s rights. Whoever takes one over turns it back on, and it then runs with their rights |
| API keys | Revoked at once and never passed on. Service accounts belong to the instance, so their keys keep working |
| View links and send links they made | Stopped at once |

A user can export their own docs and files at any time, as a readable export (see [App export and import](17-backups-and-exports.md#app-export-and-import)). End-to-end docs are decrypted in their browser.
