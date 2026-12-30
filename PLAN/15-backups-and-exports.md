# Backups and exports

## Backups and recovery

Every app now depends on one machine, so a full restore to a new machine must be a tested routine.

- Backups go to Google Drive, encrypted, at least once a day. The host decides what to send, and a small script on the machine [delivers it](#sending-them). The place is a setting in the host’s `config.yaml` and can be swapped. They cover the databases, files, the live files of [public sites](21-outside-services.md#public-sites) and the updates that wait, config, and a copy of every repo with its history, so no code is lost if a repo disappears from its Git host.
- secret.key is saved separately from the data when the host is [set up](23-operations.md#saving-the-keys), and never goes to Drive. Without it, host-sealed records cannot be opened.
- [Throwaway data](09-data.md#throwaway-data) is left out, so a restore brings those collections back empty. So are the log lines of pages and lambdas, but not the activity log. The files of [datasets](09-data.md#datasets) are left out too, and are built again.
- The default is to keep 7 daily, 4 weekly and 12 monthly backups. This can be changed in the config.
- The key that opens backups is kept with the copy of secret.key, away from both Drive and the EliteDesk. Someone who gets into the Drive account cannot read the backups, and losing the EliteDesk does not lose the key. The host itself has only the public half, so it can make backups but not open them.
- A scheduled test restores the latest backup into an empty host and checks that it starts. It runs on another machine that holds the key, because the EliteDesk does not. The owner names that machine in the host’s `config.yaml`, and until then the Host screen says that backups are not being tested. The test opens real data, so it deletes what it opened when it ends, and it never starts schedules or always-on lambdas, or sends anything out.
- **Copies that the EliteDesk cannot delete**: the EliteDesk can delete backups from Drive, because it clears out old ones, so whoever broke into it could too. The restore-test machine therefore keeps the 4 newest backups that passed, still encrypted, with the uploaded files they need. It fetches them itself, and the EliteDesk has no way in to it. Its disk must be encrypted, because it holds the backup key as well.
- Targets: at most 24 hours of lost data and at most 4 hours of downtime. The scheduled test also measures how long a restore takes, and the owner is alerted if it goes past the target.

### Sending them

The machine already has a backup job that copies every Docker app’s files each night. The host does not use it, because that job would pause every app at once, send everything anew each time, and take `secret.key` along. It only skips the host.

- **What the host prepares**: each night one encrypted file with the records of its databases, its config and a list of all that belongs to it, from the same moment. Calls keep running meanwhile.
- **What is sent once**: uploaded files, the packages of each version and the copies of the repos. They never change, and are encrypted. One stays in Drive until no kept backup needs it.
- **What delivers it**: a small script on the machine asks the host every 2 minutes what to send or delete in Drive, does that, and says how it went. So the list of removed access is there within minutes too (see [Restoring](#restoring)).
- **A folder of its own** in Drive, with the 7 daily, 4 weekly and 12 monthly backups.
- **A failed or missing backup** shows under Needs attention and sends an [alert](23-operations.md#alerts).

### What encryption does not cover

End-to-end encryption stops other people reading a doc. It does not stop the doc being lost, deleted, overwritten or damaged, so end-to-end docs need backups like everything else.

- The host backs up end-to-end docs as ciphertext with their wrapped keys. It never needs to open them.
- A backup cannot replace a lost key. If nobody with access to a doc has a working device or a recovery key, the doc is lost even with a good backup. With [owner recovery](10-encryption.md#owner-recovery) on, the owner can still open it, and with [host escrow](10-encryption.md#host-escrow) the host can. Where owner recovery is off, the shell makes each person save a recovery key before their first end-to-end doc. Where it is on, the shell only offers one.

### Restoring

- **Onto a new machine**: the owner puts the saved `secret.key` in place and gives the backup key to the restore command, which uses it only in memory. The host then starts with the restored data instead of the [first setup](23-operations.md#setting-up-the-host).
- The owner can restore the whole host, one instance, one app’s data, or one doc or file. Single docs come from revisions or the trash first, and from a backup only if those are gone. The live host cannot open its own backups, so a part is taken out where the saved keys are, as a sealed [export](#app-export-and-import), and then imported.
- **No access comes back**: removed members, revoked devices and keys, cancelled invites, purged docs, and collections and instances deleted for good must stay gone after a restore. The host sends an encrypted list of these to Drive as they happen, and applies it before the restored data goes live. An instance that was put away since the backup is in the trash after a restore too. A removed member is listed with the instance they left, and a purged doc by its [UUID](09-data.md#doc-ids). A doc that [moved](14-copies-and-mirrors.md#moving-a-person) is listed with the instance it left. So the list never touches their other instances or a newer doc with the same ID. What came back with an import after it was deleted for good is listed as back, and stays. Everyone signs in again after a full restore.
- **Mirrors** are paused after a restore, because the two sides may no longer match. Each one compares its docs first. Where the sides differ, the later change wins and the other is kept in the history. If one side has lost a doc, it gets it back, unless it is on the list above.
- **Older revisions**: a restore brings back older versions, which devices normally warn about (see [Threat model](16-threat-model.md)). After a restore, each device says so, gives the date of the backup, and asks the user once to accept it.

## App export and import

This is for whole apps. One person’s data has [an export of its own](14-copies-and-mirrors.md#between-two-hosts), in the same format.

Every app can be exported to one file and imported again, on the same host or a different one. The host does this for every app, so apps need no code for it. It is for moving, copying or archiving an app; host backups are for disasters.

**What is in the file**

- The app’s own `config.yaml`, and its pages and lambdas with their UUIDs, aliases, `config.yaml` files, and code at the exact commit, with the shared folders they list.
- The collections that those pages and lambdas list, or that those lambdas write, with their settings, docs, files, revisions, groups and shares. The person exporting picks one instance or all of them. An app owns no data, so the export screen lists these collections first and marks any that another app also uses.
- Schedules, triggers and which always-on lambdas were on. All of them are imported switched off.
- The settings and live files of its public sites, and the settings of its public endpoints. They are imported switched off and without their addresses, and the owner gives new ones.
- The settings of the datasets that its lambdas list, without their files. They are built again after the import.
- In a sealed one, the owner’s signed list and sealed account keys. Only the owner’s passkey, a device of theirs or the recovery key opens those. Without them no other host could open the end-to-end docs.
- Never sessions, API keys, sign-in links, or connected accounts and their keys. Secrets are left out and listed by name, so they can be entered again.

**Two kinds of export**

| Kind | What it holds | Who can make it | Where it can be imported |
| --- | --- | --- | --- |
| Sealed (default) | Everything. End-to-end docs stay as ciphertext with their wrapped keys. Host-readable docs have their doc keys wrapped with the export’s own key | The owner, or an instance admin for their own instance | Any host. End-to-end docs open only for the same people. On a different host their browser counts as a new device, so they approve it from an existing device or use their recovery key |
| Readable | Plain JSON and the original files, for use outside the host. Holds host-readable docs, plus the end-to-end docs that the person exporting can open, which their browser decrypts | The owner or an instance admin, for docs they can read; any user, for their own docs | Any host, as new docs, or any other software |

- A sealed export is locked with a passphrase. A readable export is not encrypted, and the screen says so.
- A readable export lists every doc it had to leave out, so nobody takes a partial export for a full one.
- An export is a snapshot from one moment, with a checksum for each item. Large exports run as a job and can resume.
- Exports are not scheduled. The nightly backup has every app, and a part of it can be made into an export at any time (see [Restoring](#restoring)).

**Importing**

- Only the owner can import an app, because it brings code. The host checks the file and shows a preview first: what is new, what clashes, which secrets are missing, and which people it cannot match. Nothing changes and no code runs until the owner confirms.
- For each clash the choice is skip, replace, or keep both. What is replaced can be undone in the app.
- Skip and replace keep the original UUIDs and doc IDs, so links still work.
- Keep both gives the copy a new UUID and ID. An end-to-end doc is bound to its UUID, so a member’s device must re-encrypt the copy. Until then it shows as waiting.
- **A host that is not set up yet** can take its owner from a sealed export, with the recovery key. That is how an app moves to a [packed one](#running-an-app-without-the-host) with its end-to-end docs.
- On a different host, people are matched by their public key or placed by hand, never by name alone. A person placed by hand gets access to end-to-end docs only when a member shares them again.
- **History** comes along only if nothing was ever done in the instance that it goes to. Anywhere else, undo would put docs back over newer ones.
- An import that is stopped goes on where it was, and can be undone as a whole. If another app on that host already has or had the slug, the owner picks a new one. An [address of its own](03-routes-and-addresses.md#an-apps-own-address) is not brought along.
- The file format follows the one-version rule: fields are only ever added, so an old export can always be imported.

## Running an app without the host

Every app can also be packed to run by itself in Docker, on a machine that has no ProjectLambda. The host does this for every app, so apps need no code for it.

`docker/pack.sh <slug>`, on the machine of the host, writes one file, which `docker load` turns into an image. The image holds a small copy of the host with only that app in it, because a page and its lambdas always need something to do sign-in, storage and calls. Once it is made, it never contacts the host it came from.

**What is in the file**

- The host program, at the version that made the file.
- The app’s own `config.yaml`, its pages and lambdas at their live versions, every lambda that those call in turn, and the [shared folders](02-functions-and-repos.md#shared-code) they list. The host finds all of these from the `config.yaml` files. If one is missing, nothing is packed and the owner is told which.
- The built image of each lambda, so nothing is built or downloaded on the other machine.
- The settings of the collections and datasets it uses, without their docs and files. A dataset is built on the other machine, before the lambdas that need it can answer.
- Never secrets, keys, accounts or people. The secrets it needs are listed by name in the example `config.yaml` that comes with it.

**How it runs**

- **One container**, with a `config.yaml`, a `secret.key` and a data folder of its own. The first start is the usual [setup](23-operations.md#setting-up-the-host), with an owner of its own.
- **It opens in the app.** `/` leads to the app, and there is no home screen. The app keeps its slug, so its paths stay the same (`/todo/card/...`).
- **Its address** is written in its own `config.yaml`, and an [address the app has on the host](03-routes-and-addresses.md#an-apps-own-address) is not packed. It is a tunnel of its own, or `localhost` on the same machine, as for [the host](03-routes-and-addresses.md#reaching-the-host).
- **Public sites and endpoints** are packed switched off and without their addresses. The site server is in the same container, as a user of its own that can read only the folder of the sites.
- **Its data** starts empty, or comes from a [sealed export](#app-export-and-import) of the app. The two copies are separate from then on.
- **It is frozen.** It watches no repo and does not update itself, security updates included. A newer version is a new file, started with the same settings and data folder.
- **Backups** are up to whoever runs it. It can make exports, but the host’s nightly backup does not include it.
- It runs only on the kind of processor it was made for.

**How its lambdas run**

Firecracker needs `/dev/kvm`, which many machines do not give to a container.

| | With `/dev/kvm` | Without |
| --- | --- | --- |
| Runner | [Firecracker](18-sandbox.md#firecracker-in-docker), as on the host | An ordinary process, with the lambda’s image as its root folder and a user of its own |
| Can read `secret.key` or the databases | No | No, because of its user and root folder |
| Wall around it | A VM | Weaker: it shares the kernel with the packed host |
| `allowed_hosts` | Enforced | Not enforced |

- It uses Firecracker when it can, and says at each start which of the two it uses.
- Running without Firecracker has to be switched on in its `config.yaml`. It is for an app whose code its owner trusts, never for the main host.
- Starting a process with another user and root folder takes five of the permissions that Docker gives every container by itself (`SETUID`, `SETGID`, `SYS_CHROOT`, `MKNOD`, `CHOWN`). Only the part that starts lambdas keeps them, and the packed host has none.

**With or without ProjectPortal**

This is chosen when the app is packed: `docker/pack.sh <slug>` leaves ProjectPortal out, and `docker/pack.sh <slug> --portal` builds it in.

- **Built in**: the packed app speaks the portal contract, so ProjectPortal can list and manage it. It still runs by itself when no portal is connected.
- **Left out**: the file has no portal code at all, so there is nothing to switch on later. To change it, pack the app again and keep the same settings and data folder.
- The main host never speaks the portal contract, and its program does not have that code. It is compiled in when an app is packed with it.
