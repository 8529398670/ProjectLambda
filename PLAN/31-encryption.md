# Encryption

## Data, keys and E2EE

Each doc and file has its own random key, and the host never stores a key that opens an end-to-end doc, unless host escrow is on. It handles one only in memory, while it carries a lambda call that needs it. Doc keys are wrapped by group keys, group keys for each member’s user key, and user keys for each of their devices (see [Key hierarchy](#key-hierarchy-and-instances)). Sharing with one more person is one more wrap.

| Layer | Primitive | What it protects |
| --- | --- | --- |
| Transport | HTTPS from the browser to Cloudflare, then the tunnel’s own encryption to the host | Everything on the wire, though Cloudflare itself can read what is not end-to-end (see [Threat model](37-threat-model.md)) |
| Doc bodies | XChaCha20-Poly1305 (AEAD), one 256-bit key per doc | Doc contents; the server stores only ciphertext |
| Binding | Associated data = the doc’s [UUID](30-data.md#doc-ids), revision and algorithm ID | Stops the host swapping one doc’s ciphertext for another, or passing an old revision off as a newer one. Serving an old version as it was is caught by devices (see [Threat model](37-threat-model.md)) |
| Files | XChaCha20-Poly1305 per piece, each piece bound to file ID and piece index | Large files; pieces decrypt alone, so range reads work |
| Device keys | X25519 + ML-KEM-768 key pair per device, made in the browser, private key never leaves it. On a linked computer, the helper makes it | Unwraps the user’s key |
| Key wrapping | Hybrid sealed box: X25519 + ML-KEM-768 (X-Wing), then XChaCha20-Poly1305 | User and group keys wrapped for a member’s public key |
| Signatures | Ed25519 per device, and per lambda in each instance | For end-to-end docs, proves who wrote a change, who may write, and which devices belong to a person; the host cannot forge a person’s |
| Key derivation | BLAKE2b (keyed) | Subkeys from one root key, one per purpose |
| At rest on the host | XChaCha20-Poly1305 with subkeys from `secret.key` (webserver spec) | Host records, sessions, routing metadata; key rotation re-seals |

Every ciphertext starts with a one-byte algorithm ID. A primitive can then be swapped later without a new API version, which fits the one-version rule.

Post-quantum: every wrap to a public key uses a hybrid of X25519 and ML-KEM-768 (Kyber), so a copy of wrapped keys taken now cannot be opened later by a quantum computer. Both parts must break for the wrap to break. This covers giving a group key to a new member, approving a new device, and drop box entries. Symmetric parts (XChaCha20-Poly1305, doc keys wrapped by a group key, BLAKE2b) are already safe with 256-bit keys. The libraries for each language are in Key libraries below. X-Wing is still an IETF draft, so the algorithm ID covers a later change. Signatures stay Ed25519 for now, and the algorithm ID lets them move to ML-DSA later.

- **Two modes per doc**, set when it is made. The collection sets the default, which is host-readable unless changed:
  - **End-to-end**: only members’ devices hold the key. A lambda on the host sees the doc only when a caller passes its key with that one call. One on a person’s own computer can open it with that computer’s [device keys](43-on-your-computer.md#end-to-end-docs). The key passes through the host’s memory to the sandbox and is never stored (see [Doc keys in lambda calls](#doc-keys-in-lambda-calls)).
  - **Host-readable**: the doc key is also wrapped with a host key, so schedules and triggers can open it. The host can read it, and the doc says so.
- **New devices**: an existing device approves a new one (QR code or sign-in link) and wraps its keys for it. A printed recovery key covers losing every device.
- **Passkeys (optional)**: WebAuthn with the PRF extension gives each passkey a stable secret in the browser. A passkey counts as a device of its own: it has its own keys on the person’s device list, and the host keeps the private half, sealed with the passkey’s secret, which it never sees. So a passkey can approve a new browser without a second device.
- **When a browser loses its keys**: Safari [deletes what a site has saved](https://webkit.org/tracking-prevention/) after 7 days of use without a tap or key press on that site, and anyone can clear their browser. The person stays signed in, because the cookie is kept, and host-readable docs work as before. End-to-end docs do not open until the browser has keys again. A passkey fixes that in one step on the host’s own page. Without one, another device or the recovery key is needed.
- **Offering a passkey**: the app offers one when a person makes or first opens an end-to-end doc. Apps added to the home screen are exempt from Safari’s rule.
- **Not every passkey can do this**, and some browsers say yes when it does not work. So when a passkey is made, the shell asks it for its secret twice. Only if both answers are the same does it become a device with keys of its own. Otherwise it is used for signing in only, and the person is told that end-to-end docs in a new browser need another device or the recovery key. A passkey is never the only way in, because the recovery key is still offered first.
- **Removing a member**: see [Key hierarchy](#key-hierarchy-and-instances) below. Old revisions stay under the old key.
- **Routing metadata stays plaintext**: IDs, owner, collection, revision, timestamps. Doc bodies and file contents do not.
- **Keys and tokens that the owner or an instance admin enters** are not sealed. They are plain text in the `config.yaml` files on the host (see [Keys and tokens](60-config-reference.md#keys-and-tokens)), and encrypted in every backup.
- **Search and query:** the host can query the body of a host-readable doc, but only the routing metadata of an end-to-end doc. Searching end-to-end bodies happens in the browser, over an index the shell keeps encrypted.
- **Actions**, which make undo possible, hold old values, so they are sealed like the doc they belong to: with its key for an end-to-end doc, and as a host record otherwise (see [Actions](33-undo-and-history.md#actions)).
- **Data saved for working offline** is sealed on the device with a key that the browser keeps. End-to-end docs stay under their own keys there too (see [Offline](34-offline.md#working-offline)).
- **Lambdas on a person’s computer** are sent and stored as encrypted packages: XChaCha20-Poly1305 with one random key per version, and a SHA-512 of the contents. The host keeps the package key as a host record. It seals the key to the helper’s public key for each run (see [Encrypted until it runs](43-on-your-computer.md#encrypted-until-it-runs)).

## Key libraries

The keys use published standards and drafts, so any language can work with them. These were tested against each other in Dec 2026:

| Where | Library | Notes |
| --- | --- | --- |
| Host (Go 1.26.5) | `crypto/mlkem`, `crypto/ecdh`, `crypto/sha3` and `crypto/ed25519`, plus `golang.org/x/crypto` 0.62.0 for XChaCha20-Poly1305 and BLAKE2b | The host combines the first three itself, as X-Wing defines |
| Browser (WebAssembly) | libsodium.js 0.8.4 | This is the C library compiled to WebAssembly. X-Wing is built in |
| C | libsodium 1.0.22 | The first version with X-Wing |
| Rust | `x-wing` 0.1.1, `chacha20poly1305` 0.11, `ed25519-dalek` 3.0, `blake2` 0.11 | The `x-wing` crate says it has never been independently audited. Prefer libsodium from Rust where that matters |
| Rust as WebAssembly | The same crates, built for `wasm32-wasip1` | For lambdas on the WebAssembly runner |

- **Result**: all five agreed with each other in every pairing, in both directions, over five rounds of random keys. The test covered X-Wing, XChaCha20-Poly1305, Ed25519 and keyed BLAKE2b. Changed ciphertexts, associated data and messages were refused, or for X-Wing gave a different secret, as it should.
- **In the browser**, the shell checks the library each time it starts, against fixed examples with known answers. If one is wrong, end-to-end docs stay closed and nothing is sealed, so a faulty browser cannot damage a doc. Everything else keeps working.
- The same test belongs in the host’s own tests, in real browsers too, and runs again whenever one of these libraries is updated.
- The shell’s page policy (CSP) must allow `'wasm-unsafe-eval'`, which browsers need before they run WebAssembly. The shell always gets it, and an app’s page only if its `config.yaml` says `wasm: true`.

## Key hierarchy and instances

There are two key trees, and they follow the same nesting as the data: owner, instance, group, doc. The host tree seals what the host must read. The user tree seals what only people may read. Neither tree has a key that opens the other, unless host escrow is on.

| Level | Host tree (host holds it) | User tree (only devices hold it) | Isolation it gives |
| --- | --- | --- | --- |
| Host | `secret.key` | none | Nothing is sealed with it directly; only subkeys |
| Host records | A BLAKE2b subkey of `secret.key`; seals the host’s own database of people, devices, sessions and apps | none | Kept apart from every instance’s data |
| Instance | Instance root key, a BLAKE2b subkey of `secret.key`; seals that instance’s own database | none | One instance’s key cannot open another’s database. A request’s scope comes from its credential, so it reaches one instance only |
| User | none | User key pair (X25519 + ML-KEM-768), wrapped once for each of the user’s devices | A new device needs one wrap, not one per doc |
| Group | none | Group key, wrapped for each member’s user key | Joining a group = one wrap. Leaving = a new group key |
| Doc and file | Host key wrap, only on host-readable docs | Doc key, wrapped by the group key or for single users. The key of an attached file is wrapped by its doc’s key. An end-to-end drop box also has its own key pair (X25519 + ML-KEM-768), with the private key wrapped the same way | One leaked doc key opens one doc |
| Session | Session keys and API keys, scoped to one instance | none | A page or key in instance A cannot call into instance B |

- **Nothing is shared across instances.** A doc key is only ever wrapped for people in the doc’s own instance. A [copy or mirror](35-copies-and-mirrors.md) in another instance is a separate doc with its own key.
- **Moving an account to another instance** moves the user’s wrapped keys with the data. Docs need no re-encryption, because the user key does not change. A host-readable doc gets a new host wrap, because that one uses the instance’s key. What goes along and what stays is in [Moving a person](35-copies-and-mirrors.md#moving-a-person).
- **Removing someone** makes a new group key and wraps it for everyone who stays. The host stops serving them the group’s docs at once, and each doc gets a new doc key the next time it is written, because the person removed may have kept the old one. They can still read anything they already downloaded.
- **Lambdas run in one instance.** On the host, they get a doc key only from the caller for one call, or from the host wrap on a host-readable doc in that same instance.
- **Owner**: the owner holds the host tree and can read host-readable docs. The owner cannot read end-to-end docs unless a member shares them or host escrow is on.

## Doc keys in lambda calls

A call that carries a doc key is a **keyed call**. Nothing readable from it is written to disk, by these rules:

- **On the way**: the shell seals the keys and the input to the host’s public key, with the same hybrid sealed box as everything else, and the host seals the result, and anything it sends live, to a one-time key from the shell. Cloudflare carries the call but cannot read it.
- **Queue and retries**: the input and the keys wait in memory only, and are wiped when the call ends, including its retries. If the host restarts first, the call fails with an error and the caller sends it again. A keyed call is never saved to run later.
- **Saved results**: a job’s result, or a result kept for an idempotency key, is sealed to the caller’s public user key before it is saved. The shell opens it. A caller with no user key, such as a view link, can only wait for the result, and it is not saved.
- **Logs**: the host keeps only the lambda, caller, times, status and error code. Log lines, stderr, error messages, progress text and stream chunks go live to the caller and are not saved.
- **Callbacks** carry only the job ID and status.
- **Memory**: keyed calls always use a fresh sandbox, which is never snapshotted. The host runs with crash dumps off, and with swap off or encrypted.
- **The lambda itself**: a lambda given a key can read that doc and could copy it elsewhere. The page shows which lambda gets the doc, and the member’s trust in that lambda is part of the choice.

## Host escrow (owner setting)

The owner can let the host read everything, except docs that an exempt user is in. The setting is in the host’s `config.yaml`, for example `encryption.host_escrow: true`, and it is off by default.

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
  4. The owner’s device signs the recovery statement (see [Signed device and access lists](32-access-and-sharing.md#signed-device-and-access-lists)), so the person’s write rights carry over.
  5. The old devices and sessions are revoked, and the recovery is recorded in the activity log.
- **Shown to users**: an owner setting (for example `encryption.show_escrow`), set per instance or per user, has two values:
  1. `shown`: pages tell users that escrow is on.
  2. `hidden`: no page labels a doc end-to-end, so nothing tells a user that a doc is end-to-end when it is not.
  No setting labels a doc end-to-end when the host can read it.
