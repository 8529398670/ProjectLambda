# Data and encryption

## Data, keys and E2EE

Each doc and file has its own random key, and the host never stores a key that opens an end-to-end doc, unless host escrow is on. It handles one only in memory, while it carries a lambda call that needs it. Doc keys are wrapped by group keys, group keys for each member’s user key, and user keys for each of their devices (see [Key hierarchy](#key-hierarchy-and-instances)). Sharing with one more person is one more wrap.

| Layer | Primitive | What it protects |
| --- | --- | --- |
| Transport | HTTPS from the browser to Cloudflare, then the tunnel’s own encryption to the host | Everything on the wire, though Cloudflare itself can read what is not end-to-end (see [Threat model](04-sign-in-and-threats.md#threat-model)) |
| Doc bodies | XChaCha20-Poly1305 (AEAD), one 256-bit key per doc | Doc contents; the server stores only ciphertext |
| Binding | Associated data = doc ID, revision and algorithm ID | Stops the host swapping one doc’s ciphertext for another, or passing an old revision off as a newer one. Serving an old version as it was is caught by devices (see [Threat model](04-sign-in-and-threats.md#threat-model)) |
| Files | XChaCha20-Poly1305 per piece, each piece bound to file ID and piece index | Large files; pieces decrypt alone, so range reads work |
| Device keys | X25519 + ML-KEM-768 key pair per device, made in the browser, private key never leaves it | Unwraps the user’s key |
| Key wrapping | Hybrid sealed box: X25519 + ML-KEM-768 (X-Wing), then XChaCha20-Poly1305 | User and group keys wrapped for a member’s public key |
| Signatures | Ed25519 per device, and per lambda in each instance | Proves who wrote a change, who may write, and which devices belong to a person; the host cannot forge a person’s |
| Key derivation | BLAKE2b (keyed) | Subkeys from one root key, one per purpose |
| At rest on the host | XChaCha20-Poly1305 with subkeys from `secret.key` (webserver spec) | Host records, sessions, routing metadata; key rotation re-seals |

Every ciphertext starts with a one-byte algorithm ID. A primitive can then be swapped later without a new API version, which fits the one-version rule.

Post-quantum: every wrap to a public key uses a hybrid of X25519 and ML-KEM-768 (Kyber), so a copy of wrapped keys taken now cannot be opened later by a quantum computer. Both parts must break for the wrap to break. This covers giving a group key to a new member, approving a new device, sharing across instances, and drop box entries. Symmetric parts (XChaCha20-Poly1305, doc keys wrapped by a group key, BLAKE2b) are already safe with 256-bit keys. The libraries for each language are in Key libraries below. X-Wing is still an IETF draft, so the algorithm ID covers a later change. Signatures stay Ed25519 for now, and the algorithm ID lets them move to ML-DSA later.

- **Two modes per doc**, set when it is made. The collection sets the default, which is host-readable unless changed:
  - **End-to-end**: only members’ devices hold the key. A lambda sees the doc only when a caller passes its key with that one call. The key passes through the host’s memory to the sandbox and is never stored (see [Doc keys in lambda calls](#doc-keys-in-lambda-calls)).
  - **Host-readable**: the doc key is also wrapped with a host key, so scheduled runs and doc-change triggers can open it. The host can read it, and the doc says so.
- **New devices**: an existing device approves a new one (QR code or sign-in link) and wraps its keys for it. A printed recovery key covers losing every device.
- **Passkeys (optional)**: WebAuthn with the PRF extension gives each passkey a stable secret in the browser, which can unlock the device keys without a password.
- **Removing a member**: see [Key hierarchy](#key-hierarchy-and-instances) below. Old revisions stay under the old key.
- **Routing metadata stays plaintext**: IDs, owner, collection, revision, timestamps. Doc bodies and file contents do not.
- **Secrets** for lambdas are host-readable docs, each with its own key, scoped to the lambdas that use them.
- **Search and query:** the host can query the body of a host-readable doc, but only the routing metadata of an end-to-end doc. Searching end-to-end bodies happens in the browser, over an index the key frame keeps encrypted.

### Key libraries

The keys use published standards and drafts, so any language can work with them. These were tested against each other in Dec 2026:

| Where | Library | Notes |
| --- | --- | --- |
| Host (Go 1.26.5) | `crypto/mlkem`, `crypto/ecdh`, `crypto/sha3` and `crypto/ed25519`, plus `golang.org/x/crypto` 0.62.0 for XChaCha20-Poly1305 and BLAKE2b | The host combines the first three itself, as X-Wing defines |
| Browser (WebAssembly) | libsodium.js 0.8.4 | This is the C library compiled to WebAssembly. X-Wing is built in |
| C | libsodium 1.0.22 | The first version with X-Wing |
| Rust | `x-wing` 0.1.1, `chacha20poly1305` 0.11, `ed25519-dalek` 3.0, `blake2` 0.11 | The `x-wing` crate says it has never been independently audited. Prefer libsodium from Rust where that matters |
| Rust as WebAssembly | The same crates, built for `wasm32-wasip1` | For lambdas on a later WebAssembly runner |

- **Result**: all five agreed with each other in every pairing, in both directions, over five rounds of random keys. The test covered X-Wing, XChaCha20-Poly1305, Ed25519 and keyed BLAKE2b. Changed ciphertexts, associated data and messages were refused, or for X-Wing gave a different secret, as it should.
- **Not tested yet**: the WebAssembly versions ran in Node, not in a real browser.
- The same test belongs in the host’s own tests, and runs again whenever one of these libraries is updated.
- The key frame’s page policy (CSP) must allow `'wasm-unsafe-eval'`, which browsers need before they run WebAssembly. Only the key frame gets it, not the app’s pages.

### Collections and queries

A collection belongs to the instance, not to an app or a person. Each doc and file in it still has its own owner and its own sharing, so being able to use a collection does not mean being able to read what is in it.

- **Setting one up**: on the host’s screen or by API. Like an app, it is one `config.yaml` kept by the host, edited as a form or as raw text. It has a UUID and a name that is unique in the instance.
- **Managing it**: the person who makes it can change its settings and give others that right, and so can an instance admin. Managing a collection does not let anyone read its docs.
- **A page or lambda cannot make one.** If a page lists a collection that does not exist, the host says so and a person creates it.
- **Who made a doc**: a doc made by a lambda belongs to the person who started the call.

| Setting | What it decides | Default |
| --- | --- | --- |
| Who sees a new doc | Only its maker, a group, or everyone in the instance. A team board would use a group | Only its maker |
| Encryption of a new doc | Host-readable or end-to-end | Host-readable |
| Who can add docs | Roles or groups | Any user in the instance; not viewers |
| Indexes | The fields to keep indexed for filters and sorting, and the fields to search as text | None |

Changing a default affects only docs made afterwards. Any single doc can still be shared or set differently.

**Sharing a set of docs**: docs that belong together are shared through a group. A page can make a group, add people to it and name it when it saves a doc. Adding or removing a person is then one change, however many docs the group has. The person who makes a group manages it, and can let others manage it too.

**What `query` does**

- **Filters**: equals, not equal, greater or less than, contains, starts with, and in a list, joined with and/or.
- **Text search** finds words in the fields listed for it.
- It can also sort, count and return only chosen fields, and it pages with the usual cursor.
- **Missing fields**: a filter or sort can say what a missing field counts as, for example that a missing `done` counts as false. Without that, docs missing the field come last in a sort and match only “is missing”.
- **Permissions come first**: results and counts include only docs the caller can read.
- **No index**: a query on a field with no index still works by reading each doc, up to a limit. Past that it fails with an error that names the field to index.
- **One collection at a time.** There are no joins and no SQL. A lambda that needs two collections makes two queries.
- **End-to-end docs**: the key frame runs the same query in the browser and answers in the same shape. The first search on a new device has to download the docs to build its index. A lambda cannot search inside end-to-end docs. When a collection holds both kinds, the client library joins the two sets of results.
- Indexes of host-readable docs are sealed on disk like the docs, and the host opens them in memory to use them.

### Data without versions

There are no data versions, no migrations and no conversion scripts, for the apps or for the host itself. A doc is plain JSON, a collection has no schema, and the host never needs to know what shape a doc has. These rules keep it that way:

- **Fields are only ever added.** This is the same rule as the wire format. A field is never renamed and never changes its type or meaning. Something new gets a new field.
- **Nothing is dropped by accident.** `set` changes only the fields it names and leaves all the others alone, including ones the code has never heard of. Writing over a whole doc is a separate verb, `replace`.
- **A missing field is normal.** Code reads it with a default, and so do queries.
- **Small changes have their own verbs**, so code does not have to read a doc, change it and write it all back.
- **Indexes look after themselves.** An index is the host’s own copy, not data. When a field is added to a collection’s index list, the host builds the index in the background and no doc changes.
- **The host’s own records** (users, sessions, apps, settings) follow the same rules. A host update never converts its database, and going back to the version before it works on the same data.

A field that is no longer used stays in the docs that have it, which does no harm. A doc’s revision number only counts its edits, and has nothing to do with its shape.

| Doc verb | What it does |
| --- | --- |
| get | Returns one doc or several by ID, whole or only chosen fields |
| create | Makes a doc only if its ID is free, and answers 409 if not. This is how something is kept unique |
| set | Changes only the fields it names, and makes the doc if there is none. A field inside another is named by its path |
| replace | Writes over the whole doc |
| remove a field | Clears a field in that one doc, such as a due date that no longer applies |
| add to a number | Adds or subtracts. When two people do it at once, both count |
| add to a list, remove from a list | Changes only those items. When two people do it at once, both stay |
| delete, restore | Moves a doc to the trash and back |
| list, query | See above |
| batch write | Does several of these together, all or nothing, up to 500 by default. If one is refused, none happen |
| watch | Follows a doc, a query or a whole collection (see [Live updates and channels](07-calls-and-contract.md#live-updates-and-channels)) |
| revisions, undo | Shows earlier copies of a doc, and goes back to one |

**End-to-end docs** have the same verbs. The host cannot see their fields, so the key frame opens the doc, makes the change and saves it. If someone else saved first, it gets the new copy and makes the change again by itself. In a keyed call, the host does this in memory.

### Doc keys in lambda calls

A call that carries a doc key is a **keyed call**. Nothing readable from it is written to disk, by these rules:

- **On the way**: the key frame seals the keys and the input to the host’s public key, with the same hybrid sealed box as everything else, and the host seals the result, and anything it sends live, to a one-time key from the frame. Cloudflare carries the call but cannot read it.
- **Queue and retries**: the input and the keys wait in memory only, and are wiped when the call ends, including its retries. If the host restarts first, the call fails with an error and the caller sends it again. A keyed call is never saved to run later.
- **Saved results**: an async result, or a result kept for an idempotency key, is sealed to the caller’s public user key before it is saved. The key frame opens it. A caller with no user key, such as a view link, can only wait for the result, and it is not saved.
- **Logs**: the host keeps only the lambda, caller, times, status and error code. Log lines, stderr, error messages, progress text and stream chunks go live to the caller and are not saved.
- **Callbacks** carry only the job ID and status.
- **Memory**: keyed calls always use a fresh sandbox, which is never snapshotted. The host runs with crash dumps off, and with swap off or encrypted.
- **The lambda itself**: a lambda given a key can read that doc and could copy it elsewhere. The page shows which lambda gets the doc, and the member’s trust in that lambda is part of the choice.

### Key hierarchy and instances

There are two key trees, and they follow the same nesting as the data: owner, instance, group, doc. The host tree seals what the host must read. The user tree seals what only people may read. Neither tree has a key that opens the other, unless host escrow is on.

| Level | Host tree (host holds it) | User tree (only devices hold it) | Isolation it gives |
| --- | --- | --- | --- |
| Host | `secret.key` | none | Nothing is sealed with it directly; only subkeys |
| Instance | Instance root key, a BLAKE2b subkey of `secret.key`; seals that instance’s own database | none | One instance’s key cannot open another’s database. A request’s scope comes from its credential, so it reaches one instance only |
| User | none | User key pair (X25519 + ML-KEM-768), wrapped once for each of the user’s devices | A new device needs one wrap, not one per doc |
| Group | none | Group key, wrapped for each member’s user key | Joining a group = one wrap. Leaving = a new group key |
| Doc and file | Host key wrap, only on host-readable docs | Doc key, wrapped by the group key or for single users. A drop box doc also has its own key pair (X25519 + ML-KEM-768), with the private key wrapped the same way | One leaked doc key opens one doc |
| Session | Session keys and API keys, scoped to one instance | none | A page or key in instance A cannot call into instance B |

- **Sharing across instances** wraps a doc key for a user key in the other instance. The host routes only the ciphertext and the wrap, and the share must be allowed in the config of both sides.
- **Moving an account to another instance** moves the user’s wrapped keys with the data. Docs need no re-encryption, because the user key does not change.
- **Removing someone** makes a new group key and wraps it for everyone who stays. The host stops serving them the group’s docs at once, and each doc gets a new doc key the next time it is written, because the person removed may have kept the old one. They can still read anything they already downloaded.
- **Lambdas run in one instance.** They get a doc key only from the caller for one call, or from the host wrap on a host-readable doc in that same instance.
- **Owner**: the owner holds the host tree and can read host-readable docs. The owner cannot read end-to-end docs unless a member shares them or host escrow is on.

### Host escrow (owner setting)

The owner can let the host read everything, except docs that an exempt user is in. The setting is in the owner’s top-level `config.yaml`, for example `encryption.host_escrow: true`, and it is off by default.

- **On**: every doc, file and group key is also wrapped with the instance’s host key, unless an exempt user is a member. Docs with a host wrap act as host-readable: lambdas, schedules and triggers can open any of them, and the owner can recover data when every device is lost.
- **Per instance**: the owner can turn escrow on or off for each instance. An instance admin cannot turn it off where the owner turned it on.
- **Per user**: the owner can set escrow to on, off or inherit for each user. Inherit is the default and follows the instance. Only the owner can change it. A user set to off is exempt: any end-to-end doc or group they are in gets no host wrap. When an exempt user joins, or a member becomes exempt, the existing host wraps are deleted and new keys are made, as in Turning it off. Docs set to host-readable stay host-readable.
- **Warning**: before an exempt user is added to a doc or group, the app warns the person adding them that the host can no longer recover it.
- **Turning it on later**: new keys get a host wrap at once. Older keys get one the next time a member’s device opens them, because only a device can unwrap them.
- **Turning it off**: the host wraps are deleted, and each doc gets a new key the next time it is written, so a copy of an old host wrap stops working.
- **Recovering a locked-out user** (escrow on, every device lost):
  1. The owner confirms who the person is, outside the app.
  2. The owner sends a new sign-in link and resets 2FA if it was lost too. The new device makes a new user key.
  3. The host uses its wraps to open the group and doc keys the person had access to, and wraps them for the new user key. Docs with no host wrap need another member to share them again.
  4. The owner’s device signs the recovery statement (see [Signed device and access lists](#signed-device-and-access-lists)), so the person’s write rights carry over.
  5. The old devices and sessions are revoked, and the recovery is recorded in the activity log.
- **Shown to users**: an owner setting (for example `encryption.show_escrow`), set per instance or per user, has two values:
  1. `shown`: pages tell users that escrow is on.
  2. `hidden`: no page labels a doc end-to-end, so nothing tells a user that a doc is end-to-end when it is not.
  No setting labels a doc end-to-end when the host can read it.

### Access modes

Encryption alone decides only who can read. Write rights come from signatures: each change is signed with the writer’s Ed25519 key, and the host and every device reject a change whose signer has no write right on that doc. People sign with their device key.

#### Signed device and access lists

The host stores two kinds of list but cannot change them without being noticed. The rule is: **the host can refuse access by itself, but it can never add any to an end-to-end doc.**

- **Device list, one per user**: the devices and public keys that belong to that person. The first device starts the list, and each later device is added by a signature from one already on it, or from the recovery key. The user’s public key is signed the same way.
- **Access list, one per doc or group**: who the members are, what each may do (read, write, append, manage), any expiry, and which lambdas may write. The creator’s device signs the first version. Each change is signed by the device of a member with the manage right.
- **Order**: each version has a number and the hash of the one before it, so an entry cannot be dropped or slipped in. Devices remember the newest version they have seen and warn if they get an older one.
- **Checks**: before accepting a change to a doc, the host and every device check the signature, that the device is on the writer’s device list, and that the writer had the right on the access list. Before wrapping a key for someone, a device checks that person’s device list first.
- **Removing** takes effect on the host at once, even when no member’s device is online. The signed list is updated when one next is.
- **Recovery with host escrow**: a person who lost every device and the recovery key starts a new device list. The owner’s device signs a recovery statement that links it to the old one, and only where escrow is on. Other members’ devices show it as a key change.
- **Host-readable docs** use the same lists. There they give a record but not proof against the host, because the host holds the doc key and the lambdas’ signing keys.

#### Lambda write rights

**Lambdas** have no device, so each lambda has its own Ed25519 key in each instance, sealed with the instance root key. The host signs a lambda’s changes with it, and each change names the lambda and who started the call.

- On a host-readable doc, a lambda can write only what its caller can write, except lambda-only docs that list it. For a scheduled run, that is the user who made the schedule.
- On an end-to-end doc, a member must also give that lambda write right on the doc, in a grant signed by the member’s device. The grant is an entry on the doc’s access list.

#### Modes

| Mode | What the person holds | How it is enforced |
| --- | --- | --- |
| Read and write | Doc key + write right | Signature checked on every change |
| View only | Doc key, no write right | Can read; changes are rejected by the signature check |
| View link (no account) | A link ID in the path. For an end-to-end doc, also the doc key in the URL fragment (after `#`), which browsers never send to the server | Read-only. For an end-to-end doc, the host sees only the link ID, and revoking the link gives the doc a new key |
| Drop box (write only; end-to-end docs only, since on a host-readable doc a lambda does this) | The doc’s public key only (the doc has its own key pair) | Can seal new entries to the doc with the hybrid sealed box, but cannot read anything; only members open them |
| Append only | Doc key + append right | The host and devices reject edits or deletes of existing entries |
| Time-limited share | Doc key + expiry | The host stops serving after the expiry and the doc gets a new key. Anything already downloaded stays readable |
| Lambda only | No person holds the key; host wrap only | A host-readable doc that only listed lambdas can open, for example secrets |

- A key once given cannot be taken back from what was already read. Revoking means the host stops serving at once, and the doc gets a new key the next time it is written. On an end-to-end doc, only a member’s device can make that key.
- Each mode is set per doc or per share, and a group can set a default.
