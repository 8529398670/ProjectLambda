# Access and sharing

Sharing gives several people the same doc. To give someone a copy of their own, once or kept in step, see [Copies, moves and mirrors](14-copies-and-mirrors.md).

## Access modes

Encryption alone decides only who can read. The right to write is checked in one of two ways, by the kind of doc:

- **Host-readable docs**: being signed in is enough. The host checks the person’s rights, saves the change, and records who made it and from which session or key. API keys, service accounts and Claude connectors work the same way. A new phone can save as soon as its owner has signed in, with no device to approve.
- **End-to-end docs, the default**: each change is signed with the Ed25519 key of the writer’s account, which only that person’s devices can open. The host and every device reject a change whose signer has no write right on that doc. An API key or connector can read and write these only if it was [allowed to](10-encryption.md#keys-that-open-end-to-end-docs), and then signs with a key of its own. A service account cannot.

### Signed device and access lists

For end-to-end docs, the host stores two kinds of list but cannot change them without being noticed. The rule is: **the host can refuse access by itself, but it can never add any to an end-to-end doc.**

- **Device list, one per person**: the devices and public keys that belong to that person. It says which of them can open the person’s keys. Docs are signed with the key of the account, and removing a device gives the account a new one (see [Keys for everyone](steps/5.md#keys-for-everyone)). The first device starts the list, and each later device is added by a signature from one already on it, from a passkey that is on it, from the recovery key, or from the one-time key of a [restore link](10-encryption.md#owner-recovery). For the owner it is one list above all of their own accounts.
- **Access list, one per group, and one for a doc that is shared by itself** (see [Lists](steps/5.md#lists-groups-and-sharing)): who the members are, what each may do (read, write, append, manage), any expiry, and which lambdas may write. Whoever makes it signs the first version, and a member with the manage right each later one.
- **Order**: each version has a number and the hash of the one before it, so an entry cannot be dropped or slipped in. Devices remember the newest version they have seen and warn if they get an older one.
- **A linked computer** can be on the device list too, once the person approves it from another device. Changes made there are signed with its device key and name the lambda (see [End-to-end docs](20-on-your-computer.md#end-to-end-docs)).
- **Checks**: before accepting a change to an end-to-end doc, the host and every device check the signature and that the writer had the right on the access list. Before wrapping a key for someone, a device checks [whose key it is](steps/5.md#whose-key-it-is).
- **Giving a doc away**: the owner can make someone else the owner of a doc, a set of docs, or a file that stands on its own. The same step shares it with that person if they could not open it yet. The old owner keeps access only if they ask to. For an end-to-end doc, the owner’s device signs the change and wraps the key.
- **Removing yourself**: anyone can take themselves off a doc that was shared with them, and this is the one change that needs no manage right. An owner gives the doc away first. Someone who has the doc through a group leaves the group instead. With it they can bring no name and no keys for the others, and a key of a list that works is never replaced, whoever sends another one.
- **Removing** takes effect on the host at once, even when no member’s device is online. The signed list is updated when one next is.
- **Losing every device**: host-readable docs need only a new sign-in link. If the person is in no end-to-end doc or group, the new device also starts a fresh device list, because nothing depends on the old one. If they are in one, they need their recovery key, a passkey or [owner recovery](10-encryption.md#owner-recovery).
- **Someone with no keys yet**: a person’s keys are made the first time they sign in. An end-to-end doc shared with someone before that waits, and opens for them once they have signed in and a device that may share the doc has been online. Both people see that it is waiting.
- **Recovery by the owner**: with owner recovery on, the person keeps their user key and device list, and so all their rights. The owner’s device signs the one-time key of the restore link, and that key signs the new device. Other members’ devices show it as a key change.
- **Host-readable docs** have an access list too, kept by the host without signatures. They never use device lists.

### Lambda write rights

**Lambdas on the host** have no device, so each one has its own Ed25519 key in each instance, sealed with the instance root key. The host signs a lambda’s changes to end-to-end docs with it. On every kind of doc, a change by a lambda names the lambda and who started the call.

- On a host-readable doc, a lambda can write only what its caller can write. For a schedule or trigger, that is the person who made it. The one exception is a [collection that only lambdas write](09-data.md#collections-that-only-lambdas-write): there the listed lambdas write, and people only read.
- On an end-to-end doc, a member must also allow it, signed by the member’s device. For a call from a page, that is a **permit** for that one call, which the shell makes from the docs the page names (see [Keyed calls](steps/2.md#keyed-calls)). It names the lambda, its key, the docs it may change with their revisions, and whether it may add new ones, and is kept with the changes made under it.
- A lasting right is only for work with no page open, such as a [webhook that adds docs](21-outside-services.md#adding-to-end-to-end-collections). It is a [text that the member’s account signs](steps/6.md#the-signed-rights), and the member can take it back.

### Modes

The table describes end-to-end docs. On a host-readable doc the person holds no keys, and the host applies the same modes by itself.

| Mode | What the person holds | How it is enforced |
| --- | --- | --- |
| Read and write | Doc key + write right | Signature checked on every change |
| View only | Doc key, no write right | Can read; changes are rejected by the signature check |
| View link (no account) | A link ID in the path, and a secret after the `#`, which browsers never send. For end-to-end docs, the key of the doc or group is there too, and the shell never passes that on, not even to an address that the host names | Read-only. For end-to-end docs, the host never sees the doc’s key, and stopping the link gives the doc or group a new key |
| Drop box (write only) | The box’s public key only (the box has its own key pair, and its private half is sealed like the doc’s files) | Can seal new entries to the box with the hybrid sealed box, but cannot read anything; only members open them. Closing the box stops new entries, and the ones already there stay |
| Send link (no account) | A link ID in the path, a secret after the `#`, and a mark by which the browser knows the drop box’s public key from the host | The same as a drop box, for someone with no account |
| Append only | Doc key + append right | Can only use the `add to a list` verb. The host and devices reject edits or deletes of existing entries. The host also rejects an end date and bringing a doc back |
| Time-limited share | Doc key + expiry | The host stops serving after the expiry and the doc gets a new key. Anything already downloaded stays readable |
| Lambda writes | Host-readable docs only, so nobody holds a key | People read what is shared with them. The host takes changes only from the lambdas the collection lists |
| Lambda only | No person holds the key; host wrap only | A host-readable doc that nobody sees, in a collection that only lambdas write. Only the listed lambdas can open it |

- **View links** show one doc, or a whole set, such as a board with all its cards. A set is a group’s docs in the collections that the maker of the link picks, including docs added later. Making one takes the right to manage the doc or the group, because the link also shows what other people put in it. It updates live, and never shows who is in the group.
- **Limits on view links**: each visitor address gets 120 requests a minute on a link. Where the maker allowed lambdas, a link can start 1,000 calls a day. Past a limit the answer is 429, and the maker’s own use is not affected.
- **Send links** are for things like an RSVP or a short form. The maker of the drop box makes the link, and can set an end date and a highest number of entries, or stop it at any time. Each link has a rate limit, and an entry has at most 64 KB. An entry has no files yet. Everything sent counts toward the storage of the doc’s owner.
- **Drop box entries** are stored one by one beside the doc, so a busy box does not run into the size limit of a doc. A doc can have 100 boxes, and one account 1,000 in an instance. A trigger on the collection can react to a new entry, for example to send a notification.
- A key once given cannot be taken back from what was already read. Revoking means the host stops serving at once, and the doc gets a new key the next time it is written. On an end-to-end doc, only a member’s device can make that key.
- **Undo**: sharing can be undone, which takes the share back. Taking access away cannot (see [What cannot be undone](12-undo-and-history.md#what-cannot-be-undone)).
- Each mode is set per doc or per share, and a group can set a default.
