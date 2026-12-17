# Operations

## Local development

One command runs the host on a laptop with a folder of lambdas and pages, using the local process runner and test data. Firecracker needs Linux with KVM, so Macs use the local process or container runner for daily work. Firecracker tests run over SSH on a Linux machine with KVM, whose address is set in the config, in a test instance with its own data and with CPU, memory and disk caps, so they cannot disturb the live apps.

- Saving a file reloads the lambda or page.
- One command calls a lambda with sample JSON and prints the envelope and logs.
- The same tests run against the local runner and Firecracker, to catch differences before release.

## Alerts

The host tells the owner when something needs attention. Where alerts go and the limits that set them off are in the top-level config.yaml. They use the same senders as [notifications](07-calls-and-contract.md#notifications).

- Alerts cover low disk space, a failed backup or restore test, a failed build, a lambda that keeps failing, and a connected service that stopped working.
- A small check on a different machine watches the host itself, because a host that is down cannot report it. It uses the public address, so it also notices when the tunnel is down.

## Removing apps and users

- Removing an app removes only its `config.yaml`. Its pages, lambdas and data stay, because another app may use them. Each can be removed on its own: removing a lambda stops its schedules and API keys at once, and deleted docs and files stay in the trash until it is emptied.
- If a lambda or page disappears from its repo, it stops being served, but its data is kept.
- **Removing a user**: their access ends at once. Their sessions, devices and running jobs stop, and every group they were in gets a new key (see [Key hierarchy](05-data-and-encryption.md#key-hierarchy-and-instances)). The host then lists everything they own, with the apps that use it, and an admin decides:

| What they own | What happens |
| --- | --- |
| Docs and files | Passed to another user, or to the trash. An end-to-end doc can only be passed on by a device that can open it, or by the host when host escrow is on |
| Repos, with their lambdas and pages | Passed to another user, keeping their UUIDs, aliases and data. If nobody takes them, they stop being served and their data is kept. They keep running until the admin decides |
| Collections they manage | Management passes to another user, or to the instance admin if nobody is chosen. The docs inside follow the first row |
| Connected accounts | Disconnected, and their tokens deleted |
| Git access tokens | Deleted. The new owner adds their own, and a private repo gets no updates until then |
| Schedules and incoming webhooks | Paused at once, because they run with that user’s rights. The new owner turns each one back on, and it then runs with the new owner’s rights |
| API keys | Revoked at once and never passed on. Service accounts belong to the instance, so their keys keep working |
| View links they made | Stopped at once |

- A user can export their own docs and files at any time, as a readable export (see [Backups and recovery](#backups-and-recovery)). End-to-end docs are decrypted in their browser.

## Backups and recovery

Every app now depends on one machine, so a full restore to a new machine must be a tested routine.

- Backups go to Google Drive, encrypted, at least once a day. They use the nightly backup job that already runs on the EliteDesk. The place is a setting in the top-level config.yaml and can be swapped. They cover the databases, files, config and the list of repos with their commits.
- secret.key is backed up separately from the data, and never goes to Drive. Without it, host-sealed records cannot be opened.
- The default is to keep 7 daily, 4 weekly and 12 monthly backups. This can be changed in the config.
- The key that opens backups is kept with the copy of secret.key, away from both Drive and the EliteDesk. Someone who gets into the Drive account cannot read the backups, and losing the EliteDesk does not lose the key. The host itself has only the public half, so it can make backups but not open them.
- A scheduled test restores the latest backup into an empty host and checks that it starts. It runs on another machine that holds the key, because the EliteDesk does not.
- Targets: at most 24 hours of lost data and at most 4 hours of downtime. The scheduled test also measures how long a restore takes, and the owner is alerted if it goes past the target.

### Using the nightly backup job

The job copies every Docker app’s files on its own, so it would pick up the host without being told. The host needs a little more than that, so it prepares its own backup and the job only delivers it.

- **What the host prepares**: each night it writes one encrypted file with its databases, config and repo list, all from the same moment. Calls keep running meanwhile.
- **Uploaded files are sent once.** They never change after upload, and they are already encrypted. A deleted file stays in Drive until no kept backup needs it.

The job needs four changes for this:

| Today | What the host needs |
| --- | --- |
| Copies every folder an app uses | Sends only what the host prepared. It skips the live data, the image cache and secret.key |
| Pauses each app while it copies the databases | Never pauses the host, because that would freeze every app at once |
| Keeps the newest 2 backups, for all apps together | The host gets its own folder in Drive, with the 7 daily, 4 weekly and 12 monthly backups |
| Runs once a night, and a failed run tells no one | Also sends the list of removed access within minutes (see [Restoring](#restoring)), and a failed or missing backup sets off an alert |

### What encryption does not cover

End-to-end encryption stops other people reading a doc. It does not stop the doc being lost, deleted, overwritten or damaged, so end-to-end docs need backups like everything else.

- The host backs up end-to-end docs as ciphertext with their wrapped keys. It never needs to open them.
- A backup cannot replace a lost key. If nobody with access to a doc has a working device or a recovery key, the doc is lost even with a good backup, unless host escrow was on. The app asks each user to save a recovery key before they make their first end-to-end doc.

### Restoring

- The owner can restore the whole host, one instance, one app’s data, or one doc or file. Single docs come from revisions or the trash first, and from a backup only if those are gone.
- **No access comes back**: removed members, revoked devices and keys, and purged docs must stay gone after a restore. The host sends an encrypted list of these to Drive as they happen, and applies it before the restored data goes live. Everyone signs in again after a full restore.
- **Older revisions**: a restore brings back older versions, which devices normally warn about (see [Threat model](04-sign-in-and-threats.md#threat-model)). After a restore, each device says so, gives the date of the backup, and asks the user once to accept it.

### App export and import

Every app can be exported to one file and imported again, on the same host or a different one. The host does this for every app, so apps need no code for it. It is for moving, copying or archiving an app; host backups are for disasters.

**What is in the file**

- The app’s own `config.yaml`, and its pages and lambdas with their UUIDs, aliases, `config.yaml` files, and code at the exact commit.
- The collections those pages list, with their settings, docs and files, plus lambda-only docs that list those lambdas (except secrets), with revisions, groups and shares. An app owns no data, so the export screen lists these collections first and marks any that another app also uses.
- Schedules, which are imported switched off.
- Never sessions, API keys, sign-in links or connected accounts. Secrets are left out and listed by name, so they can be entered again.

**Two kinds of export**

| Kind | What it holds | Who can make it | Where it can be imported |
| --- | --- | --- | --- |
| Sealed (default) | Everything. End-to-end docs stay as ciphertext with their wrapped keys. Host-readable docs have their doc keys wrapped with the export’s own key | An app admin | Any host. End-to-end docs open only for the same people. On a different host their browser counts as a new device, so they approve it from an existing device or use their recovery key |
| Readable | Plain JSON and the original files, for use outside the host. Holds host-readable docs, plus the end-to-end docs that the person exporting can open, which their browser decrypts | An app admin, for docs they can read; any user, for their own docs | Any host, as new docs, or any other software |

- A sealed export is locked with a passphrase or a recipient’s public key. A readable export is not encrypted unless the person chooses a passphrase, and the screen warns them.
- A readable export lists every doc it had to leave out, so nobody takes a partial export for a full one.
- An export is a snapshot from one moment, with a checksum for each item. Large exports run as a job and can resume.
- Exports can be scheduled per app, sealed only, to the same place as the backups.

**Importing**

- The host checks the file and shows a preview first: what is new, what clashes, which secrets are missing, and which people it cannot match. Nothing changes until the user confirms.
- For each clash the choice is skip, replace, or keep both. Replace makes a backup of the current data first.
- Skip and replace keep the original UUIDs and doc IDs, so links still work.
- Keep both gives the copy new IDs. An end-to-end doc is bound to its ID, so a member’s device must re-encrypt the copy. Until then it shows as waiting.
- On a different host, people are matched by their public key or placed by hand, never by name alone. A person placed by hand gets access to end-to-end docs only when a member shares them again.
- An import goes in fully or not at all. Imported code is treated like code from a new repo: it runs only after the person importing approves it.
- The file format follows the one-version rule: fields are only ever added, so an old export can always be imported.
