# Backups and exports

## Backups and recovery

Every app now depends on one machine, so a full restore to a new machine must be a tested routine.

- Backups go to Google Drive, encrypted, at least once a day. They use the nightly backup job that already runs on the EliteDesk. The place is a setting in the host’s `config.yaml` and can be swapped. They cover the databases, files, config, and a copy of every repo with its history, so no code is lost if a repo disappears from its Git host.
- secret.key is saved separately from the data when the host is [set up](50-operations.md#saving-the-keys), and never goes to Drive. Without it, host-sealed records cannot be opened.
- [Throwaway data](30-data.md#throwaway-data) is left out, so a restore brings those collections back empty.
- The default is to keep 7 daily, 4 weekly and 12 monthly backups. This can be changed in the config.
- The key that opens backups is kept with the copy of secret.key, away from both Drive and the EliteDesk. Someone who gets into the Drive account cannot read the backups, and losing the EliteDesk does not lose the key. The host itself has only the public half, so it can make backups but not open them.
- A scheduled test restores the latest backup into an empty host and checks that it starts. It runs on another machine that holds the key, because the EliteDesk does not. The owner names that machine in the host’s `config.yaml`, and until then the Host screen says that backups are not being tested. The test opens real data, so it deletes what it opened when it ends, and it never starts schedules or always-on lambdas, or sends anything out.
- **Copies that the EliteDesk cannot delete**: the EliteDesk can delete backups from Drive, because it clears out old ones, so whoever broke into it could too. The restore-test machine therefore keeps the 4 newest backups that passed, still encrypted, with the uploaded files they need. It fetches them itself, and the EliteDesk has no way in to it. Its disk must be encrypted, because it holds the backup key as well.
- Targets: at most 24 hours of lost data and at most 4 hours of downtime. The scheduled test also measures how long a restore takes, and the owner is alerted if it goes past the target.

### Using the nightly backup job

The job copies every Docker app’s files on its own, so it would pick up the host without being told. The host needs a little more than that, so it prepares its own backup and the job only delivers it.

- **What the host prepares**: each night it writes one encrypted file with its databases, config and repos, all from the same moment. Calls keep running meanwhile.
- **Uploaded files are sent once.** They never change after upload, and they are already encrypted. A deleted file stays in Drive until no kept backup needs it.

The job needs four changes for this:

| Today | What the host needs |
| --- | --- |
| Copies every folder an app uses | Sends only what the host prepared. It skips the live data, the image cache and secret.key |
| Pauses each app while it copies the databases | Never pauses the host, because that would freeze every app at once |
| Keeps the newest 7 backups, for all apps together | The host gets its own folder in Drive, with the 7 daily, 4 weekly and 12 monthly backups |
| Runs once a night. A failed or missing backup already sends an alert through iPB, which runs on the same machine | Also sends the list of removed access within minutes (see [Restoring](#restoring)). A failed or missing backup of the host also shows under Needs attention, and the machine that [watches the host](50-operations.md#alerts) sends the alert when the EliteDesk cannot |

### What encryption does not cover

End-to-end encryption stops other people reading a doc. It does not stop the doc being lost, deleted, overwritten or damaged, so end-to-end docs need backups like everything else.

- The host backs up end-to-end docs as ciphertext with their wrapped keys. It never needs to open them.
- A backup cannot replace a lost key. If nobody with access to a doc has a working device or a recovery key, the doc is lost even with a good backup. With [owner recovery](31-encryption.md#owner-recovery) on, the owner can still open it, and with [host escrow](31-encryption.md#host-escrow) the host can. Where owner recovery is off, the shell makes each person save a recovery key before their first end-to-end doc. Where it is on, the shell only offers one.

### Restoring

- **Onto a new machine**: the owner puts the saved `secret.key` in place and gives the backup key to the restore command, which uses it only in memory. The host then starts with the restored data instead of the [first setup](50-operations.md#setting-up-the-host).
- The owner can restore the whole host, one instance, one app’s data, or one doc or file. Single docs come from revisions or the trash first, and from a backup only if those are gone.
- **No access comes back**: removed members, revoked devices and keys, cancelled invites, purged docs, and collections and instances deleted for good must stay gone after a restore. The host sends an encrypted list of these to Drive as they happen, and applies it before the restored data goes live. A removed member is listed with the instance they left, and a purged doc by its [UUID](30-data.md#doc-ids). A doc that [moved](35-copies-and-mirrors.md#moving-a-person) is listed with the instance it left. So the list never touches their other instances or a newer doc with the same ID. Everyone signs in again after a full restore.
- **Mirrors** are paused after a restore, because the two sides may no longer match. Each one compares its docs first. Where the sides differ, the later change wins and the other is kept in the history. If one side has lost a doc, it gets it back, unless it is on the list above.
- **Older revisions**: a restore brings back older versions, which devices normally warn about (see [Threat model](37-threat-model.md)). After a restore, each device says so, gives the date of the backup, and asks the user once to accept it.

## App export and import

This is for whole apps. One person’s data has [an export of its own](35-copies-and-mirrors.md#between-two-hosts), in the same format.

Every app can be exported to one file and imported again, on the same host or a different one. The host does this for every app, so apps need no code for it. It is for moving, copying or archiving an app; host backups are for disasters.

**What is in the file**

- The app’s own `config.yaml`, and its pages and lambdas with their UUIDs, aliases, `config.yaml` files, and code at the exact commit, with the shared folders they list.
- The collections that those pages and lambdas list, or that those lambdas write, with their settings, docs, files, revisions, groups and shares. The person exporting picks one instance or all of them. An app owns no data, so the export screen lists these collections first and marks any that another app also uses.
- Schedules, triggers and which always-on lambdas were on. All of them are imported switched off.
- Never sessions, API keys, sign-in links, or connected accounts and their keys. Secrets are left out and listed by name, so they can be entered again.

**Two kinds of export**

| Kind | What it holds | Who can make it | Where it can be imported |
| --- | --- | --- | --- |
| Sealed (default) | Everything. End-to-end docs stay as ciphertext with their wrapped keys. Host-readable docs have their doc keys wrapped with the export’s own key | The owner, or an instance admin for their own instance | Any host. End-to-end docs open only for the same people. On a different host their browser counts as a new device, so they approve it from an existing device or use their recovery key |
| Readable | Plain JSON and the original files, for use outside the host. Holds host-readable docs, plus the end-to-end docs that the person exporting can open, which their browser decrypts | The owner or an instance admin, for docs they can read; any user, for their own docs | Any host, as new docs, or any other software |

- A sealed export is locked with a passphrase or a recipient’s public key. A readable export is not encrypted unless the person chooses a passphrase, and the screen warns them.
- A readable export lists every doc it had to leave out, so nobody takes a partial export for a full one.
- An export is a snapshot from one moment, with a checksum for each item. Large exports run as a job and can resume.
- Exports can be scheduled per app, sealed only, to the same place as the backups.

**Importing**

- Only the owner can import an app, because it brings code. The host checks the file and shows a preview first: what is new, what clashes, which secrets are missing, and which people it cannot match. Nothing changes and no code runs until the owner confirms.
- For each clash the choice is skip, replace, or keep both. Replace makes a backup of the current data first.
- Skip and replace keep the original UUIDs and doc IDs, so links still work.
- Keep both gives the copy new UUIDs and IDs. An end-to-end doc is bound to its UUID, so a member’s device must re-encrypt the copy. Until then it shows as waiting.
- On a different host, people are matched by their public key or placed by hand, never by name alone. A person placed by hand gets access to end-to-end docs only when a member shares them again.
- An import goes in fully or not at all. If another app on that host already has or had the slug, the owner picks a new one.
- The file format follows the one-version rule: fields are only ever added, so an old export can always be imported.
