# Data

## Collections and queries

A collection belongs to the instance, not to an app or a person. Each doc and file in it still has its own owner and its own sharing, so being able to use a collection does not mean being able to read what is in it.

- **Setting one up**: the owner or an instance admin does it, on the host’s screen or by API. Like an app, it is one `config.yaml` kept by the host, edited as a form or as raw text. It has a UUID and a name that is unique in the instance.
- **Managing it**: the owner and the instance admins can change its settings, and can give another person that right. Managing a collection does not let anyone read its docs.
- **A page or lambda cannot make one.** If a page or lambda lists a collection that does not exist, the host says so and a person creates it (see [Instances and groups](07-people-and-permissions.md#instances-and-groups)).
- **Who made a doc**: a doc made by a lambda belongs to the person who started the call, except in a [collection that only lambdas write](#collections-that-only-lambdas-write).

| Setting | What it decides | Default |
| --- | --- | --- |
| Who sees a new doc | Only its maker, a group, or everyone in the instance. A team board would use a group (see below for which one) | Only its maker |
| What others can do with a new doc | Read it, only add to its lists, or change it, which includes deleting it | In a group, what the group lets each member do. For everyone in the instance, read it |
| Who can change docs | People, as each doc is shared, or only chosen lambdas (see [below](#collections-that-only-lambdas-write)) | People |
| Encryption of a new doc | End-to-end or host-readable (see [Which mode to pick](10-encryption.md#which-mode-to-pick)) | End-to-end |
| Who can add docs | Roles or groups | Any user in the instance; not viewers |
| Indexes | The fields to keep indexed for filters and sorting, and the fields to search as text | None |

Changing a default affects only docs made afterwards, except that [encryption](10-encryption.md#which-mode-to-pick) can also be switched for docs that already exist. Any single doc can still be shared or set differently.

**Which group a new doc goes to**: whoever makes the doc names the group, and it must be one they are in. A collection can also name one fixed group, used when the doc names none. With neither, the host answers 400 and makes no doc, so a card never ends up where its team cannot see it.

**What others can do with it**: whoever makes a doc can also say whether the others may read it, only add to its lists, or change it. In a group, nobody gets more than the group lets them do. A viewer never changes anything, whatever a doc says.

**Docs made by a lambda**: a lambda can say who sees a doc when it makes one, and what they can do with it, in the same way as a page. It can name only groups that the person it acts for is in. Sharing a doc that already exists stays with pages, except in a collection that only lambdas write.

**Sharing a set of docs**: docs that belong together are shared through a group. A page can make a group, add people to it and name it when it saves a doc. Adding or removing a person is then one change, however many docs the group has. The person who makes a group manages it, and can let others manage it too. A new member can read and change the group’s docs, unless whoever adds them picks less. A view link can show the whole set to someone with no account (see [Modes](11-access-and-sharing.md#modes)).

**What `query` does**

- **Filters**: equals, not equal, greater or less than, contains, starts with, and in a list, joined with and/or.
- **Text search** finds words in the fields listed for it.
- It can also sort, count and return only chosen fields, and it pages with the usual cursor.
- **Totals**: it can give the sum, average, smallest and largest of a number field, for all the matches or for each group. A group is one or two fields, and a date can be grouped by day, week, month or year in a time zone the caller names. Docs where the field is missing or not a number are left out of that total, and the answer says how many.
- **Missing fields**: a filter or sort can say what a missing field counts as, for example that a missing `done` counts as false. Without that, docs missing the field come last in a sort and match only “is missing”.
- **Permissions come first**: results, counts and totals include only docs the caller can read.
- **No index**: a query on a field with no index still works by reading each doc, up to 10,000 docs by default. Past that it fails with an error that names the field to index.
- **One collection at a time.** There are no joins and no SQL. A lambda that needs two collections makes two queries.
- **End-to-end docs**: the shell runs the same query in the browser and answers in the same shape. The first search on a new device has to download the docs to build its index. A lambda can query only the end-to-end docs that came with its call. When a collection holds both kinds, the client library joins the two sets of results.
- **The exact rules**, such as how texts are ordered and compared, are in [Queries](steps/2.md#queries).
- Indexes of host-readable docs are sealed on disk like the docs, and the host opens them in memory to use them.

### Collections that only lambdas write

Some data has rules that only code can keep, such as a game board, a balance or a payment status. If people could change those docs directly, they could skip the rules. So a collection’s settings can list the lambdas that write it, under `written_by`.

- **People can only read.** Only the listed lambdas can make, change, share or delete a doc there, whoever called them. The host refuses everyone else, the owner included, whether it comes from a page, an API key or a connector. A page that uses the collection lists it as `read`.
- **Short live messages** are the exception, because they are not saved. The lambda can let people send them on the doc’s [channel](05-contract.md#live-updates-and-channels), such as how far each player is in a race.
- **The lambda keeps the rules.** The host tells it who is calling and with which role, and it has to refuse what they may not do. A call started by a viewer or a view link still changes nothing. One from a [public endpoint](21-outside-services.md#public-endpoints) has nobody behind it, and reaches the collection only if the owner ticked it for that endpoint.
- **Who sees each doc**: the lambda decides when it makes the doc, and can change it later. It can name any person or group in the instance, everyone, or nobody. A doc that nobody sees can be opened only by the listed lambdas, like the cards still in the deck.
- **A doc belongs to the collection, not to a person.** Removing someone does not touch it, and it counts toward the collection’s own storage limit. Whoever manages the collection can bring one back from the trash, without being able to read it.
- **Who picks the lambdas**: whoever manages the collection, on the host’s screen or by API. Nothing in a repo can add one. If a listed lambda is removed, the docs stay readable and the manager can pick another. A lambda that runs [on a person’s computer](20-on-your-computer.md#what-the-host-does-not-trust-it-with) cannot be listed, because that person could skip its rules.
- **Outside events fit too.** A webhook that marks an order as paid, or a nightly schedule that adds up totals, can write here for everyone, although it acts for one person. The collection still has to be one that was chosen for it.
- **Always host-readable**, because the host is what enforces this. An instance whose [overall pick](10-encryption.md#the-overall-pick) lets the host open nothing cannot have one. For an end-to-end doc, a member can let a lambda write to that one doc (see [Lambda write rights](11-access-and-sharing.md#lambda-write-rights)).

### Throwaway data

Some data is only useful for a while, such as a saved answer from another service, or positions that change every few seconds. Two settings on a collection cover it:

- **`delete_after`**: each doc is deleted that long after it was last saved. In a normal collection it goes to the trash, like any deleted doc. Whoever makes a doc can also give it its own time with `delete_at`, in any collection.
- **`throwaway: true`**: the collection keeps no old copies, no actions and no trash, and backups leave its docs out. It needs a `delete_after`. Deleting is final there, whether a person does it or the time runs out.

In a throwaway collection:

- **Undo and history** do not cover its docs. Undoing an action that also changed other docs puts those back and leaves these alone.
- **After a restore** the collection is there, but empty, so nothing that matters belongs in it. The screen says so when the setting is turned on.
- **On time**: a doc past its time is never served, even if its space is given back a little later. Its attached files go with it. No device signs that an end-to-end doc went this way, so the shell believes the host about it (see [Threat model](16-threat-model.md)).
- **Triggers** are not set off when the time runs out.
- **Offline** is `off` unless the collection says otherwise.
- **Storage** counts its docs only while they exist.
- Turning `throwaway` on for a collection that has docs deletes their old copies, actions and trash, so the host asks first. Turning it off keeps the docs and starts keeping copies from then on.

### Doc IDs

- **Unique in its collection.** Whoever makes a doc can choose its ID, such as `settings` or `2026-12-17`. Another collection or instance can have the same one, so every verb names the collection and every link names the instance.
- **A UUID underneath.** Every doc also gets a random UUID that is never used again. If nobody chooses an ID, the UUID is the ID. Keys, signatures, old copies, attached files, view links and the list of removed docs all go by the UUID, so a new doc that takes a free ID is never mixed up with the old one.
- **In the trash, an ID is still taken**, so a restored doc always gets its own back. It is free again once the doc is deleted for good. A small signed record without data stays, so that a device which was away can tell that the doc was deleted and not hidden.
- **IDs are not private.** The host can read them, they show in links, and `create` has to say when one is taken, even to someone who cannot see that doc. So nothing personal belongs in a chosen ID.

## Files

There is one kind of file, whatever its size. A file has its own key and never changes after it is uploaded, so a new picture is a new file. Its ID follows from its key, so a dishonest host cannot pass off another file. It is either attached to a doc or on its own.

- **Attached to a doc**: the file follows the doc. Whoever can open the doc can open the file, through a share, a group or a view link, with nothing more to set. It is end-to-end when the doc is.
- **Keys**: a file’s key is wrapped by a key that follows from the doc’s own one. When a device gives the doc a new key, new files get a new one too, so whoever could open the doc only before cannot open files that come later. The keys that older files had are one sealed list with the doc, so a new doc key means one more thing to seal, not one for each file.
- **Deleting and restoring**: the file goes to the trash with its doc, and comes back with it.
- **Old copies**: a file stays as long as any kept copy of the doc still uses it, or an action that can still be undone needs it, so undo never brings back a broken picture.
- **Name**: the name is kept beside the contents, so a file can be renamed without a new upload. The name of an end-to-end file is sealed like its contents.
- **Small copies of pictures**: when a page uploads a picture, the client library first makes two smaller ones in the browser, 512 and 2,048 pixels on the longest side, turned the right way up. `get` can ask for `small` or `medium`, so a grid of photos loads quickly. They are files of their own, with their own keys, and what is sealed in them says of which file they are. So this works for end-to-end files too, and the host never has to open a picture. A script or lambda can send its own small copies with the upload. If there is none, because the browser could not read the picture or nothing was sent, `get` returns the original and says so.
- **Never run as a page**: the host sends every file as a download, never as a web page, so an uploaded HTML file cannot run as part of the app. A page can still show pictures and videos, because showing them runs nothing. Publishing a file on a [public site](21-outside-services.md#public-sites) makes a copy there, at another address, and changes nothing here.
- **On its own**: the file has its own owner and sharing, like a doc.
- Which doc a file is attached to is routing metadata, so the host can see it even when both are end-to-end.

## Datasets

Some lambdas need a lot of data that rarely changes and that everyone shares, such as the roads of a whole country or a search index over thousands of texts. A **dataset** is a disk with ready-made files that any number of sandboxes read at once. A lambda opens a file on it like any other, or maps it into memory, and nothing is copied or loaded first.

- **Setting one up**: like a collection. An instance admin makes one for their instance, or the owner makes one that every instance shares. It has a name, a size and one lambda that builds it, all in a `config.yaml` on the host (see [Dataset](24-config-reference.md#dataset)).
- **Using it**: a lambda lists it under `datasets` in its `config.yaml` and finds it at `/datasets/<name>`, read-only. The name means the one of the instance the call runs in, or else the shared one. A missing or never built dataset is an error that names it.
- **Building it**: the lambda in `built_by` runs as a [job](17-calls-and-jobs.md#long-jobs) and starts a build. It has an empty disk of the dataset’s size at `/build/<name>`, writes its files there, and says that it is finished. It can list the dataset too, and copy over what stays the same.
- **Going live**: the host first runs the health samples of the lambdas that list it on the new disk. If one fails, the old dataset stays and the owner is told. Calls that are running keep the disk they started with, ready sandboxes are replaced, and an always-on lambda starts again as for a [new version](17-calls-and-jobs.md#always-on-lambdas). The old disk is deleted when nothing uses it any more.
- **A build that stops** halfway or fails changes nothing, and its disk is deleted.
- **Memory**: what a lambda reads counts toward the memory of its sandbox only while there is room, so 512 MB is enough for a dataset of many GB. The machine keeps the parts that are read most in its own free memory, so the next sandbox gets them quickly.

**Public or private**

| | `public: true` | Private, the default |
| --- | --- | --- |
| What it is made from | Only the internet and the build lambda’s own files. The build job reaches no docs, files, secrets or accounts | Anything the build job can read |
| On the machine’s disk | As it is, so it is read at full speed | Encrypted. The host has the key and gives it only to the sandboxes that use the dataset. Reading is slower, about 40 MB a second on the first machine |
| On [Most private](10-encryption.md#the-overall-pick) | Allowed | Not possible, because the host can open it |

- **A keyed call can never build one**, so nothing from an end-to-end doc gets in.
- **Whoever can call a lambda that lists it** can learn what that lambda gives away of it. A private dataset therefore holds only what all of them may see, or its lambda checks who is calling. The screen that makes one says so.
- **Only what can be made again.** Datasets are not in backups. After a restore the host starts the builds by itself, and until one is done, the lambdas that need it answer 503. Whatever cannot be made again belongs in docs or files.
- **Space**: a dataset takes its place under the disk ceiling, and during a build the new one does as well. A build that would not leave [15% free](#when-the-disk-fills-up) is not started, and says how much is missing.
- **Only for lambdas in a VM on the host.** The WebAssembly runner and a person’s computer have no disks to attach.

## Data without versions

There are no data versions, no migrations and no conversion scripts, for the apps or for the host itself. A doc is plain JSON, a collection has no schema, and the host never needs to know what shape a doc has. These rules keep it that way:

- **Fields are only ever added.** This is the same rule as the wire format. A field is never renamed and never changes its type or meaning. Something new gets a new field.
- **Nothing is dropped by accident.** `set` changes only the fields it names and leaves all the others alone, including ones the code has never heard of. Writing over a whole doc is a separate verb, `replace`.
- **A missing field is normal.** Code reads it with a default, and so do queries.
- **Small changes have their own verbs**, so code does not have to read a doc, change it and write it all back.
- **Field paths** are written as JSON Pointers (RFC 6901), such as `/address/city`. A top-level field can also go by its plain name, such as `due`. This is the same in every verb, in filters and sorting, and in a collection’s index list.
- **Things edited one by one are stored by ID, not in a list.** For a checklist, use an object with one entry per item, such as `/checklist/<id>/done`, and a field in each entry for its order. Two people can then change different items at once. A write to a position in a list is refused, because positions shift.
- **Dates** are written in the RFC 3339 format: a moment in UTC, such as `2026-12-17T15:00:00Z`, or a plain day, such as `2026-12-17`. Dates of the same kind then sort correctly as text.
- **Indexes look after themselves.** An index is the host’s own copy, not data. When a field is added to a collection’s index list, the host builds the index in the background and no doc changes.
- **The host’s own records** (users, sessions, apps, settings) follow the same rules. A host update never converts its database, and going back to the version before it works on the same data.

A field that is no longer used stays in the docs that have it, which does no harm. A doc’s revision number only counts its edits, and has nothing to do with its shape.

| Doc verb | What it does |
| --- | --- |
| get | Returns one doc or several by ID, whole or only chosen fields |
| create | Makes a doc only if its [ID](#doc-ids) is free, and answers 409 if not. This is how something is kept unique. It can name who sees the doc, such as a group, and when the doc [deletes itself](#throwaway-data) |
| set | Changes only the fields it names. Without such a doc it answers 404, unless the caller says `create: true`, which makes the doc in the same way as `create`. Otherwise a change to a doc that was never saved would make half a doc. A field inside another is named by its [path](#data-without-versions) |
| replace | Writes over the whole doc, with the same rule when there is none |
| remove a field | Clears a field in that one doc, such as a due date that no longer applies |
| add to a number | Adds or subtracts. When two people do it at once, both count |
| add to a list, remove from a list | Changes only those items. When two people do it at once, both stay. Adding puts items at the end and keeps duplicates, unless the caller asks to skip ones already there. Removing takes out every item equal to the one given |
| delete, restore, delete for good | Moves a doc to the trash and back, or removes it from the trash for good |
| list the trash | Shows the deleted docs that the caller may restore, with who deleted each one, when, and when it goes for good |
| list, query | See above |
| batch write | Does several of these together, all or nothing, up to the [size limits](#size-limits). If one is refused, none happen |
| watch | Follows a doc, a query or a whole collection (see [Live updates and channels](05-contract.md#live-updates-and-channels)) |
| revisions, go back to one | Shows earlier copies of a doc, and goes back to one. Undoing a single action is separate (see [Undo and history](12-undo-and-history.md)) |

**End-to-end docs** have the same verbs. The host cannot see their fields, so the shell opens the doc, makes the change and saves it. If someone else saved first, it gets the new copy and makes the change again by itself. In a keyed call, the host does this in memory.

## Size limits

Past a limit, the answer is 413, with the limit and the size that was sent. Anything bigger goes in a file. All of these are settings in the host’s `config.yaml`.

| What | The most |
| --- | --- |
| One doc | 1 MB and 100,000 JSON values, where an object counts as four |
| The input or result of a call | 6 MB, and 100,000 JSON values in an input. 32 KB for someone who is not signed in. A lambda with a bigger result saves a file and returns its ID |
| One batch write | 500 changes and 6 MB |
| One entry in a drop box | 64 KB, not counting files |
| A message on a channel | 16 KB |
| The note a job saves its place with | 64 KB |
| A file | The person’s storage limit |

## How long things are kept

These are the defaults. A collection’s settings can change the first three for its own docs, or [keep none of them](#throwaway-data), and the rest are changed where the table says.

| What | Kept for | Changed in |
| --- | --- | --- |
| Old copies of a doc | All of them for 30 days, then one a day for a year. The newest is always kept. While one person keeps saving the same doc, one copy is kept for each 5 minutes, so autosave does not fill the disk | The collection |
| Actions, for undo and history | 30 days (see [Undo and history](12-undo-and-history.md#how-long-it-lasts)) | The collection |
| Trash | 30 days, then deleted for good. Anyone who can delete a doc can also empty it from the trash sooner | The collection |
| A removed collection or instance | 30 days, then deleted for good | The host’s `config.yaml` |
| Attached files | As long as their doc, also in the trash. One that is deleted by itself stays as long as the trash or the actions do, whichever is more. An older copy of the doc can then name a file that is gone | |
| Uploads that never finished | 24 hours | The host’s `config.yaml` |
| Job inputs and results | The input until the job ends, the result for 7 days. After that the host answers 410 | The lambda’s `config.yaml` |
| Results kept for an idempotency key | 24 hours | The host’s `config.yaml` |
| Logs and output | 30 days, or less past the [size limits for logs](17-calls-and-jobs.md#calls) | The page’s or lambda’s `config.yaml`, and the host’s for the size |
| Each person’s notification list | 30 days | The host’s `config.yaml` |
| Live updates, for a device that comes back | 24 hours. After that it compares revisions (see [Coming back](13-offline.md#coming-back)) | The host’s `config.yaml` |
| Activity log | 1 year | The host’s `config.yaml` |
| App usage counts, and the [daily times of lambdas](23-operations.md#slow-lambdas) | 1 year | The host’s `config.yaml` |
| Problem reports | Until closed, then 30 days | The host’s `config.yaml` |
| Lambda images | The live one and the last good one always, older ones until the image cache is full | The host’s `config.yaml` |
| [Datasets](#datasets) | The live one. The one before it until no sandbox uses it | |

A doc deleted for good stays in backups until the last backup that has it is gone, but a restore never brings it back (see [Restoring](15-backups-and-exports.md#restoring)).

### When the disk fills up

The host has a ceiling on all the disk it uses (see [Sandbox and network](18-sandbox.md#sandbox-and-network)). What is left is the space under that ceiling or the free space on the real disk, whichever is less, because other apps can fill the disk too. Both are measured as a share of the ceiling. The host gives things up in this order, so that saving docs is the last thing to stop:

1. **Under 15% left** (3 GB of a 20 GB ceiling): the owner is told, old images are dropped, and monthly rebuilds and builds of [datasets](#datasets) wait.
2. **Under 5% left** (1 GB): new uploads and image builds are refused with 507. Docs still save.
3. **Under 1% left** (200 MB): nothing new is saved, and the answer is 507. People can still sign in, read and delete.

Data is never deleted early to make room, throwaway data included.

- **Deleting has to free space.** A database file (redb) never gets smaller by itself. A doc deleted for good leaves empty room inside the file, and new docs use that room first. So for docs, the host counts it as space left, and saving works again as soon as there is enough.
- **Giving it back**: when more than half of a database file is empty, the host copies it into a smaller one at a quiet time, if there is room for the copy. Only changes in that one instance wait until it is done. Files and images can then use the space.
- **What to delete**: the trash frees nothing for 30 days. So from the first step on, the Host screen shows what takes the most room, by instance, collection and person, with trash, old copies, saved jobs and logs counted apart. The owner can empty any trash there, or keep old copies for less time, without reading what is in them.
