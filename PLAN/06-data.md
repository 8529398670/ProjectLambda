# Data

## Collections and queries

A collection belongs to the instance, not to an app or a person. Each doc and file in it still has its own owner and its own sharing, so being able to use a collection does not mean being able to read what is in it.

- **Setting one up**: the owner or an instance admin does it, on the host’s screen or by API. Like an app, it is one `config.yaml` kept by the host, edited as a form or as raw text. It has a UUID and a name that is unique in the instance.
- **Managing it**: the owner and the instance admins can change its settings, and can give another person that right. Managing a collection does not let anyone read its docs.
- **A page or lambda cannot make one.** If a page lists a collection that does not exist, the host says so and a person creates it (see [Instances and groups](05-people-and-permissions.md#instances-and-groups)).
- **Who made a doc**: a doc made by a lambda belongs to the person who started the call.

| Setting | What it decides | Default |
| --- | --- | --- |
| Who sees a new doc | Only its maker, a group, or everyone in the instance. A team board would use a group (see below for which one) | Only its maker |
| Encryption of a new doc | Host-readable or end-to-end | Host-readable |
| Who can add docs | Roles or groups | Any user in the instance; not viewers |
| Indexes | The fields to keep indexed for filters and sorting, and the fields to search as text | None |

Changing a default affects only docs made afterwards. Any single doc can still be shared or set differently.

**Which group a new doc goes to**: whoever makes the doc names the group, and it must be one they are in. A collection can also name one fixed group, used when the doc names none. With neither, the host answers 400 and makes no doc, so a card never ends up where its team cannot see it.

**Docs made by a lambda**: a lambda can say who sees a doc when it makes one, in the same way as a page: the maker, a group or everyone. It can name only groups that the person it acts for is in. Sharing a doc that already exists stays with pages.

**Sharing a set of docs**: docs that belong together are shared through a group. A page can make a group, add people to it and name it when it saves a doc. Adding or removing a person is then one change, however many docs the group has. The person who makes a group manages it, and can let others manage it too.

**What `query` does**

- **Filters**: equals, not equal, greater or less than, contains, starts with, and in a list, joined with and/or.
- **Text search** finds words in the fields listed for it.
- It can also sort, count and return only chosen fields, and it pages with the usual cursor.
- **Missing fields**: a filter or sort can say what a missing field counts as, for example that a missing `done` counts as false. Without that, docs missing the field come last in a sort and match only “is missing”.
- **Permissions come first**: results and counts include only docs the caller can read.
- **No index**: a query on a field with no index still works by reading each doc, up to 10,000 docs by default. Past that it fails with an error that names the field to index.
- **One collection at a time.** There are no joins and no SQL. A lambda that needs two collections makes two queries.
- **End-to-end docs**: the key frame runs the same query in the browser and answers in the same shape. The first search on a new device has to download the docs to build its index. A lambda cannot search inside end-to-end docs. When a collection holds both kinds, the client library joins the two sets of results.
- Indexes of host-readable docs are sealed on disk like the docs, and the host opens them in memory to use them.

## Files

There is one kind of file, whatever its size. A file has its own key and never changes after it is uploaded, so a new picture is a new file. It is either attached to a doc or on its own.

- **Attached to a doc**: the file follows the doc. Whoever can open the doc can open the file, through a share, a group or a view link, with nothing more to set. It is end-to-end when the doc is.
- **Deleting and restoring**: the file goes to the trash with its doc, and comes back with it.
- **Old copies**: a file stays as long as any kept copy of the doc still uses it, so undo never brings back a broken picture.
- **Name**: the name is kept beside the contents, so a file can be renamed without a new upload. The name of an end-to-end file is sealed like its contents.
- **Never run as a page**: the host sends every file as a download, never as a web page, so an uploaded HTML file cannot run as part of the app. A page can still show pictures and videos, because showing them runs nothing.
- **On its own**: the file has its own owner and sharing, like a doc.
- Which doc a file is attached to is routing metadata, so the host can see it even when both are end-to-end.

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
| create | Makes a doc only if its ID is free, and answers 409 if not. This is how something is kept unique. It can name who sees the doc, such as a group |
| set | Changes only the fields it names, and makes the doc if there is none, in the same way as `create`. A field inside another is named by its [path](#data-without-versions) |
| replace | Writes over the whole doc |
| remove a field | Clears a field in that one doc, such as a due date that no longer applies |
| add to a number | Adds or subtracts. When two people do it at once, both count |
| add to a list, remove from a list | Changes only those items. When two people do it at once, both stay. Adding puts items at the end and keeps duplicates, unless the caller asks to skip ones already there. Removing takes out every item equal to the one given |
| delete, restore, delete for good | Moves a doc to the trash and back, or removes it from the trash for good |
| list the trash | Shows the deleted docs that the caller may restore, with who deleted each one, when, and when it goes for good |
| list, query | See above |
| batch write | Does several of these together, all or nothing, up to the [size limits](#size-limits). If one is refused, none happen |
| watch | Follows a doc, a query or a whole collection (see [Live updates and channels](12-contract.md#live-updates-and-channels)) |
| revisions, undo | Shows earlier copies of a doc, and goes back to one |

**End-to-end docs** have the same verbs. The host cannot see their fields, so the key frame opens the doc, makes the change and saves it. If someone else saved first, it gets the new copy and makes the change again by itself. In a keyed call, the host does this in memory.

## Size limits

Past a limit, the answer is 413, with the limit and the size that was sent. Anything bigger goes in a file. All of these are settings in the host’s `config.yaml`.

| What | The most |
| --- | --- |
| One doc | 1 MB |
| The input or result of a call | 6 MB. A lambda with a bigger result saves a file and returns its ID |
| One batch write | 500 changes and 6 MB |
| One entry in a drop box | 64 KB, not counting files |
| A message on a channel | 16 KB |
| The note a job saves its place with | 64 KB |
| A file | The person’s storage limit |

## How long things are kept

These are the defaults. A collection’s settings can change the first two for its own docs, and the rest are changed where the table says.

| What | Kept for | Changed in |
| --- | --- | --- |
| Old copies of a doc | All of them for 30 days, then one a day for a year. The newest is always kept. While one person keeps saving the same doc, one copy is kept for each 5 minutes, so autosave does not fill the disk | The collection |
| Trash | 30 days, then deleted for good. Anyone who can delete a doc can also empty it from the trash sooner | The collection |
| A removed collection or instance | 30 days, then deleted for good | The host’s `config.yaml` |
| Attached files | As long as their doc, and any kept copy of it that uses them | |
| Uploads that never finished | 24 hours | The host’s `config.yaml` |
| Job results | 7 days. After that the host answers 410 | The lambda’s `config.yaml` |
| Results kept for an idempotency key | 24 hours | The host’s `config.yaml` |
| Logs and output | 30 days | The page’s or lambda’s `config.yaml` |
| Activity log | 1 year | The host’s `config.yaml` |
| Lambda images | The live one and the last good one always, older ones until the image cache is full | The host’s `config.yaml` |

A doc deleted for good stays in backups until the last backup that has it is gone, but a restore never brings it back (see [Restoring](17-backups-and-exports.md#restoring)).

### When the disk fills up

The host has a ceiling on all the disk it uses (see [Sandbox and network](13-sandbox.md#sandbox-and-network)). What is left is the space under that ceiling or the free space on the real disk, whichever is less, because other apps can fill the disk too. Both are measured as a share of the ceiling. The host gives things up in this order, so that saving docs is the last thing to stop:

1. **Under 15% left** (3 GB of a 20 GB ceiling): the owner is told, old images are dropped and monthly rebuilds wait.
2. **Under 5% left** (1 GB): new uploads and image builds are refused with 507. Docs still save.
3. **Under 1% left** (200 MB): nothing new is saved, and the answer is 507. People can still sign in, read and delete.

Data is never deleted early to make room.
