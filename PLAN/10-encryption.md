# Encryption

## Data, keys and E2EE

Each doc and file has its own random key, and the host never stores a key that opens an end-to-end doc, unless [host escrow](#host-escrow) is on. It handles one only in memory, while it carries a lambda call that needs it. Doc keys are wrapped by group keys, group keys for each member’s user key, and user keys for each of their devices and, with [owner recovery](#owner-recovery), for the owner key (see [Key hierarchy](#key-hierarchy-and-instances)). Sharing with one more person is one more wrap.

| Layer | Primitive | What it protects |
| --- | --- | --- |
| Transport | HTTPS from the browser to Cloudflare, then the tunnel’s own encryption to the host. Inside both, the [sealed connection](#the-sealed-connection) from the shell to the host | Everything on the wire. Cloudflare opens the HTTPS but not the sealed connection (see [Threat model](16-threat-model.md)) |
| Doc bodies | XChaCha20-Poly1305 (AEAD), one 256-bit key per doc | Doc contents; the server stores only ciphertext |
| Binding | Associated data = a label for what is sealed, the algorithm ID, and the doc’s [UUID](09-data.md#doc-ids) and revision | Stops the host swapping one doc’s ciphertext for another, or passing an old revision off as a newer one. Serving an old version as it was is caught by devices (see [Threat model](16-threat-model.md)) |
| Files | XChaCha20-Poly1305 per piece, each piece bound to file ID and piece index | Large files; pieces decrypt alone, so range reads work |
| Device keys | X25519 + ML-KEM-768 key pair per device, made in the browser, private key never leaves it. On a linked computer, the helper makes it | Unwraps the user’s key |
| Key wrapping | Hybrid sealed box: X25519 + ML-KEM-768 (X-Wing), then XChaCha20-Poly1305 | User and group keys wrapped for a member’s public key |
| Signatures | Ed25519 per account, per device for its sessions, and per lambda in each instance | For end-to-end docs, proves who wrote a change, who may write, and which devices belong to a person; the host cannot forge a person’s |
| Key derivation | BLAKE2b (keyed) | Subkeys from one root key, one per purpose |
| At rest on the host | XChaCha20-Poly1305 with subkeys from `secret.key` (webserver spec) | Host records, sessions, routing metadata; key rotation re-seals |

Every ciphertext starts with a one-byte algorithm ID. The IDs, the exact bytes and examples with known answers are in [Sealed bytes](steps/1.md#sealed-bytes). A primitive can then be swapped later without a new API version, which fits the one-version rule.

Post-quantum: every wrap to a public key uses a hybrid of X25519 and ML-KEM-768 (Kyber), so a copy of wrapped keys taken now cannot be opened later by a quantum computer. Both parts must break for the wrap to break. This covers giving a group key to a new member, approving a new device, and drop box entries. Symmetric parts (XChaCha20-Poly1305, doc keys wrapped by a group key, BLAKE2b) are already safe with 256-bit keys. The libraries for each language are in Key libraries below. X-Wing is still an IETF draft, so the algorithm ID covers a later change. Signatures stay Ed25519 for now, and the algorithm ID lets them move to ML-DSA later.

- **Two modes per doc**, set when it is made. The collection sets the default, which is end-to-end unless changed (see [Which mode to pick](#which-mode-to-pick)):
  - **End-to-end**: only members’ devices hold the key, along with any API key or connector a member [has allowed](#keys-that-open-end-to-end-docs). A lambda on the host sees the doc only when a caller passes its key with that one call. One on a person’s own computer can open it with that computer’s [device keys](20-on-your-computer.md#end-to-end-docs). The key passes through the host’s memory to the sandbox and is never stored (see [Doc keys in lambda calls](#doc-keys-in-lambda-calls)).
  - **Host-readable**: the doc key is also wrapped with a host key, so schedules and triggers can open it. The host can read it, and the doc says so.
- **New devices**: a [sign-in link](06-sign-in.md#sign-in-links) made on a device that is already signed in opens everything with one press. A passkey does the same without a link. Otherwise an existing device approves the new one with a QR code. A printed recovery key covers losing every device.
- **Passkeys (optional)**: WebAuthn with the PRF extension gives each passkey a stable secret in the browser. A passkey counts as a device of its own: it has its own keys on the person’s device list, made from the passkey’s secret each time, so they are stored nowhere and the host never sees them. So a passkey can approve a new browser without a second device.
- **When a browser loses its keys**: Safari [deletes what a site has saved](https://webkit.org/tracking-prevention/) after 7 days of use without a tap or key press on that site, and anyone can clear their browser. The browser is then signed out as well, because its session is [tied to a key](#the-sealed-connection) that is gone. A passkey signs in and opens the docs again in one step, and so does a sign-in link from another device. A link that carries no keys only signs in, and end-to-end docs then need the recovery key.
- **Offering a passkey**: the shell offers one the first time a person signs in, because docs are end-to-end by default. One kept in iCloud Keychain, or in another password manager that syncs, is already on the person’s other devices and comes back with that account. Apps added to the home screen are exempt from Safari’s rule.
- **Not every passkey can do this**, and some browsers say yes when it does not work. So when a passkey is made, the shell asks it for its secret twice. Only if both answers are the same does it become a device with keys of its own. Otherwise it is used for signing in only, and the person is told that end-to-end docs in a new browser need another device or the recovery key. A passkey is never the only way in: there is also the recovery key, and [owner recovery](#owner-recovery) where it is on.
- **Removing a member**: see [Key hierarchy](#key-hierarchy-and-instances) below. Old revisions stay under the old key.
- **Routing metadata stays plaintext**: IDs, owner, collection, revision, timestamps. Doc bodies and file contents do not.
- **Keys and tokens that the owner or an instance admin enters** are not sealed. They are plain text in the `config.yaml` files on the host (see [Keys and tokens](24-config-reference.md#keys-and-tokens)), and encrypted in every backup.
- **Search and query:** the host can query the body of a host-readable doc, but only the routing metadata of an end-to-end doc. Searching end-to-end bodies happens in the browser, over the docs themselves, of which the shell keeps an encrypted copy.
- **Actions**, which make undo possible, hold old values, so they are sealed like the doc they belong to: with its key for an end-to-end doc, and as a host record otherwise (see [Actions](12-undo-and-history.md#actions)).
- **Data saved for working offline** is sealed on the device with a key that the browser keeps. End-to-end docs stay under their own keys there too (see [Offline](13-offline.md#working-offline)).
- **Lambdas on a person’s computer** are sent and stored as encrypted packages: XChaCha20-Poly1305 with one random key per version, and a SHA-512 of the contents. The host keeps the package key as a host record. It seals the key to the helper’s public key for each run (see [Encrypted until it runs](20-on-your-computer.md#encrypted-until-it-runs)).

### Which mode to pick

End-to-end is the default. A collection has to be host-readable when something must read its docs while nobody has them open:

| Works with | End-to-end | Host-readable |
| --- | --- | --- |
| Pages, sharing, groups, view links, offline, undo and search in the browser | Yes | Yes |
| A lambda that a page calls | Yes, as a [keyed call](#doc-keys-in-lambda-calls): always a fresh sandbox, and it is not saved if the host restarts | Yes |
| Claude connectors and API keys | Yes, for the collections ticked for that key, [while a call runs](#keys-that-open-end-to-end-docs) | Yes |
| Service accounts | No | Yes |
| Schedules, triggers and always-on lambdas | Only a schedule or trigger that runs on a [linked computer](20-on-your-computer.md#end-to-end-docs) | Yes |
| Incoming webhooks | [Can add new docs](21-outside-services.md#adding-to-end-to-end-collections), but not read or change any | Yes |
| [Collections that only lambdas write](09-data.md#collections-that-only-lambdas-write) | No | Yes |
| Publishing on a [public site](21-outside-services.md#public-sites) | Yes, from a page, at once or [at a set time](21-outside-services.md#timed-posts-and-private-drafts). What is published can be read by anyone | Yes |
| [Public endpoints](21-outside-services.md#public-endpoints) | Can add new docs, but not read or change any | Only in collections that only lambdas write |

- **With [host escrow](#host-escrow) on**, every row works as in the host-readable column, and nothing has to be switched. What a connector or API key reaches still follows [`key_access`](#the-overall-pick).
- **With the [overall pick](#the-overall-pick) on Most private**, no collection can be host-readable, and connectors and API keys open no docs.
- **The host says when it matters.** Whoever makes a schedule, trigger, webhook or service account sees which of the chosen collections are end-to-end and will stay closed to it. Someone who may change the collection gets a button to switch it. Whoever connects Claude or makes a key gets a tick box to open them instead. Where the [overall pick](#the-overall-pick) rules that out, the screen says so in place of the button or box.
- **Switching a collection** changes new docs only. For docs that already exist, each person’s own device asks once whether to switch the ones they manage, and nothing changes without a yes. Going to host-readable adds a host wrap. Going to end-to-end deletes it, and each doc gets a new key the next time it is written.
- **The host cannot switch one by itself.** The setting is signed by the device of whoever changes it, so it is changed on a screen and never with an API key. A device refuses to make host-readable docs in a collection without that signature, and tells each person once when a collection becomes host-readable.

## The overall pick

One setting, `encryption.level`, decides how private or how convenient everything is. Four details follow it, and each can still be set by hand.

| | `private` | `balanced` (the default) | `convenient` |
| --- | --- | --- | --- |
| On the screen | Most private | Balanced | Most convenient |
| `encryption.host_access`: what the host can open | `none` | `chosen` | `all` |
| `encryption.key_access`: what Claude connectors and API keys can open | `none` | `chosen` | `all` |
| `encryption.owner_recovery`: whether the owner can get people back in | Off | On | On |
| `encryption.show_recovery`: whether people are told who else can open their docs | `shown` | `shown` | `shown` |

- **`host_access`**: with `none`, no collection can be host-readable. With `chosen`, a collection is end-to-end until someone switches it. `all` is [host escrow](#host-escrow).
- **`key_access`**: with `none`, a key or connector reaches no docs at all, and nothing can be ticked. With `chosen`, the person ticks collections for each key, and the key also reaches collections that were switched to host-readable. With `all`, everything in the account is ticked on a new key, to read and change, and new collections join by themselves. Boxes can still be unticked.
- **A rule or a lock**: for end-to-end docs, `key_access` is a lock, because the key never gets what would open them. Where the host can open a doc by itself, it is a rule that the host follows.
- **Service accounts** are not covered by `key_access`. They only ever open what the host can.

**Which setting counts.** All five can be set for the host, one instance or one person, and one of the [owner’s own accounts](07-people-and-permissions.md#the-owners-own-accounts) counts as a person. For each detail, the host looks at the person first, then the instance, then the host. The first of them that says anything decides: with the detail itself if it is set there, and otherwise with the level set there. So a person with a level of their own ignores what was set by hand further up, and a detail set by hand stays when the level beside it changes.

- **Docs with several people**: the host can open an end-to-end doc by itself only if `host_access` is `all` for every person in it. The most private person in a doc decides, so making one account more convenient never opens someone else’s docs.
- **For one person**, `host_access` of `none` or `chosen` makes them [exempt from host escrow](#host-escrow). With `none`, new docs they make are end-to-end in every collection, and the screen lists the schedules and lambdas that then miss them. [Collections that only lambdas write](09-data.md#collections-that-only-lambdas-write) stay host-readable for everyone, and so do docs that others share with them.
- **For an instance with `none`**, collections that only lambdas write cannot be made, and an app that needs one says so before it is added. The [test instance](07-people-and-permissions.md#the-test-instance) ignores the level, because it has no real data.

**On the Security screen**, the owner sees the three picks, and under them the four details. A short summary says what the choices mean if the machine is stolen, for schedules while nobody is there, and for what Cloudflare could read. Each detail says either that it follows the overall pick or that it was changed here, with a button to follow it again and one for all of them. Below that are the instances and people that differ, with a button to add one.

- **When one detail settles another**, the screen says so and offers no choice. With `host_access: all`, owner recovery is on, whatever `owner_recovery` says, because nothing is left to keep from the owner. When neither the owner nor the host can open the docs, there is nothing for `show_recovery` to tell.
- **Beside the Save button**, the screen lists what would change: the collections, schedules, webhooks, lambdas and keys that would stop working or start reaching more, and the people it affects. Saving is one press, with no second question.
- **Only the owner** sees and changes these settings. An instance admin’s screens leave them out.
- **The host cannot change them by itself.** The owner’s device signs all five, and other devices act on nothing without that signature. After a change by hand in `config.yaml`, the owner’s browser asks once to confirm it, and the old value counts until then.

**What happens to what is already there:**

- **`host_access` to `none`**: collections go to end-to-end as in [Switching a collection](#which-mode-to-pick). Docs that are already host-readable need the device of someone who manages them to take over the key first, so nothing is lost. The screen counts how many the host can still open. Collections that only lambdas write stay as they are until the owner removes them, and are listed too.
- **`host_access` to or from `all`**: as in [Host escrow](#host-escrow).
- **`key_access` to `none`**: keys stop reaching docs at once, and the host deletes the sealed subkeys it kept for them.
- **`key_access` to `all`**: existing keys keep their ticks, so an old key never opens more by itself. The person gets a button to open everything for the ones they pick.
- **`owner_recovery`**: as in [Owner recovery](#owner-recovery).

The owner’s own way back in never depends on any of this. The [owner key](#the-owner-key) opens all of the owner’s own accounts on every level.

## Key libraries

The keys use published standards and drafts, so any language can work with them. These were tested against each other in Dec 2026:

| Where | Library | Notes |
| --- | --- | --- |
| Host (Rust) | `chacha20poly1305` 0.11, `blake2` 0.11, `ed25519-dalek` 3.0 and `x-wing` 0.1.1 | All Rust, so the host has no C code and no `unsafe` of its own. The `x-wing` crate has never been independently audited, but it agrees with libsodium in every test, and libsodium is always the other side of each exchange with a browser |
| Browser (WebAssembly) | libsodium.js 0.8.4, and WebCrypto for Ed25519 | The first is the C library compiled to WebAssembly, with X-Wing built in. WebCrypto can keep a signing key that no script can copy |
| C | libsodium 1.0.22 | The first version with X-Wing |
| Rust elsewhere | `x-wing` 0.1.1, `chacha20poly1305` 0.11, `ed25519-dalek` 3.0, `blake2` 0.11 | The `x-wing` crate says it has never been independently audited. Where that matters, libsodium can be used from Rust |
| Rust as WebAssembly | The same crates, built for `wasm32-wasip1` | For lambdas on the WebAssembly runner |

- **Result**: these four, and Go’s own library, agreed with each other in every pairing, in both directions, over five rounds of random keys. The test covered X-Wing, XChaCha20-Poly1305, Ed25519 and keyed BLAKE2b. Changed ciphertexts, associated data and messages were refused, or for X-Wing gave a different secret, as it should.
- **In the browser**, the shell checks the library each time it starts, against fixed examples with known answers. If one is wrong, end-to-end docs stay closed and nothing is sealed, so a faulty browser cannot damage a doc. Everything else keeps working.
- The same test belongs in the host’s own tests, in real browsers too, and runs again whenever one of these libraries is updated.
- The shell’s page policy (CSP) must allow `'wasm-unsafe-eval'`, which browsers need before they run WebAssembly. The shell always gets it, and an app’s page only if its `config.yaml` says `wasm: true`.

## Key hierarchy and instances

There are two key trees, and they follow the same nesting as the data: owner, instance, group, doc. The host tree seals what the host must read. The user tree seals what only people may read. Neither tree has a key that opens the other, unless [host escrow](#host-escrow) is on.

| Level | Host tree (host holds it) | User tree (only devices hold it) | Isolation it gives |
| --- | --- | --- | --- |
| Host | `secret.key` | none | Nothing is sealed with it directly; only subkeys |
| Host records | A BLAKE2b subkey of `secret.key`; seals the host’s own database of people, devices, sessions and apps | none | Kept apart from every instance’s data |
| Instance | Instance root key, a BLAKE2b subkey of `secret.key`; seals that instance’s own database | none | One instance’s key cannot open another’s database. A request’s scope comes from its credential, so it reaches one instance only |
| Owner | none | Owner key: one secret that gives a signing key and the key that seals the owner’s own accounts, wrapped for each of the owner’s devices and passkeys, and for the owner’s recovery key | One sign-in opens every account under it, and no account can open another |
| User | none | User key pair (X25519 + ML-KEM-768), wrapped once for each of the user’s devices, and for the owner key with [owner recovery](#owner-recovery) | A new device needs one wrap, not one per doc |
| App at its own address | none | Only subkeys: the account’s keys for signing and for docs that lambdas add, and one for each collection of the app. Kept on the host, sealed with a key of that browser | It opens one app’s collections, not the account (see [At an app’s own address](06-sign-in.md#at-an-apps-own-address)) |
| Group | none | Group key, wrapped for each member’s user key | Joining a group = one wrap. Leaving = a new group key |
| Doc and file | Host key wrap, only on host-readable docs | Doc key, wrapped by a subkey for its collection, which BLAKE2b makes from the group key, or from the user key for a doc that only one person has. A key can therefore be given one collection without the rest. The key of an attached file is wrapped by its doc’s key. An end-to-end drop box also has its own key pair (X25519 + ML-KEM-768), with the private key wrapped the same way | One leaked doc key opens one doc |
| Session | Session keys and API keys, scoped to one account in one instance. Only a key the owner makes can cover [several of their own](07-people-and-permissions.md#the-owners-own-accounts) | Subkeys of chosen collections, sealed with the secret of an API key that may open them | A page or key in instance A cannot call into instance B |

- **No key leaves its instance.** A doc key is only ever wrapped for accounts in the doc’s own instance. Between [linked instances](07-people-and-permissions.md#linked-instances), a person has an account in each, with keys of its own. A [copy or mirror](14-copies-and-mirrors.md) in another instance is a separate doc with its own key.
- **Moving an account to another instance** moves the user’s wrapped keys with the data. The contents of docs stay as they are. The key of each end-to-end doc is wrapped once more by a browser that can open it, because a wrap is bound to the [collection’s UUID](steps/2.md#sealed-and-signed-bytes), and the other instance has collections of its own. A host-readable doc gets a new host wrap, because that one uses the instance’s key. What goes along and what stays is in [Moving a person](14-copies-and-mirrors.md#moving-a-person).
- **Removing someone** makes a new group key and wraps it for everyone who stays. The host stops serving them the group’s docs at once, and each doc gets a new doc key the next time it is written, because the person removed may have kept the old one. They can still read anything they already downloaded.
- **Lambdas run in one instance.** On the host, they get a doc key only from the caller for one call, or from the host wrap on a host-readable doc in that same instance.
- **Owner**: the owner holds the host tree and can read host-readable docs. For end-to-end docs, the [owner key](#the-owner-key) opens the owner’s own accounts, and those of people with owner recovery on. The host never has that key.

## The sealed connection

Cloudflare opens the HTTPS of everything it carries. So the shell and the host seal their traffic to each other once more, for every doc, host-readable ones included. People notice nothing.

- **How**: when the shell starts, it makes one-time keys with the host through the hybrid sealed box, and both sides seal everything after that with XChaCha20-Poly1305. That covers which verb it is, the input, the answer, its status, live updates, uploads and downloads. Each message is bound to its direction and number, so one that was changed, repeated or left out is noticed and refused.
- **Tied to the browser**: at sign-in, the browser makes a signing key that it never lets any script copy out, and the host saves the public half with the session. Opening a sealed connection takes a signature from that key. The cookie only says which session it is, so a copied cookie opens nothing anywhere else.
- **The right host**: each sign-in link and invite carries a fingerprint of the host’s public key after the `#`, and the shell remembers it. Someone in the middle therefore cannot pose as the host. After a sign-in by passkey, the shell checks it against a copy sealed with the person’s own keys. A new host key counts only when the owner’s device has signed it. A sign-in by password alone has nothing to check against, so it trusts the first key it sees.
- **Links**: the secret part of every sign-in link, invite, view link and send link goes after the `#`, and the shell sends it to the host sealed. Cloudflare sees that a link was opened, but cannot use it.
- **Linked computers**: the [helper](20-on-your-computer.md#the-helper) uses the same kind of connection, with its own key.
- **If the browser loses its key**, because someone cleared it or Safari did after 7 days of use without a visit, the session ends there. A passkey signs in again with one tap, and otherwise it takes a new sign-in link. An app on the home screen is exempt from Safari’s rule.

What Cloudflare can still see:

| What | Why |
| --- | --- |
| That someone is using the host: their address, the times and sizes, and the address of the view they open | It carries the traffic |
| The files of pages, and large host-readable files that a page loads by [address](04-ui-pages.md#what-a-page-has-to-do-differently) | The browser loads these by itself, outside the shell |
| The one-time sign-in for the [home screen](06-sign-in.md#on-the-home-screen) | The phone reads it from a file that the host sends |
| What Claude connectors, plain scripts and incoming webhooks send and get | They cannot seal it. The host’s small library for scripts can |

It also delivers the shell’s code, so it could in theory change that code (see [Threat model](16-threat-model.md)).

## Doc keys in lambda calls

A call that carries a doc key is a **keyed call**. Nothing readable from it is written to disk, by these rules:

- **On the way**: the keys, the input, the result and anything sent live go through the [sealed connection](#the-sealed-connection). Cloudflare carries the call but cannot read it.
- **Which docs**: the page names them for each call, and the shell adds their keys and a [permit](11-access-and-sharing.md#lambda-write-rights). The host opens and seals the docs for the lambda, which gets the contents and never a key.
- **Queue and retries**: the input and the keys wait in memory only, and are wiped when the call ends, including its retries. If the host restarts first, the call fails with an error and the caller sends it again. A keyed call is never saved to run later.
- **Saved results**: a job’s result, or a result kept for an idempotency key, is sealed to the caller’s public user key before it is saved. The shell opens it. A caller with no user key, such as a view link, can only wait for the result, and it is not saved.
- **Logs**: the host keeps only the lambda, caller, times, status and error code. Log lines, stderr, error messages, progress text and stream chunks go live to the caller and are not saved.
- **Callbacks** carry only the job ID and status.
- **Memory**: keyed calls always use a fresh sandbox, which is never snapshotted once it has the call. It can be a [ready one](18-sandbox.md#keeping-lambdas-warm), started earlier, because that has handled no call yet. The host runs with crash dumps off, and with swap off or encrypted.
- **The lambda itself**: a lambda given a key can read that doc and could copy it elsewhere. The page shows which lambda gets the doc, and the member’s trust in that lambda is part of the choice.

## Keys that open end-to-end docs

An API key or Claude connector can open the end-to-end docs of the account it belongs to, but only while a call with it runs. This is off until the person ticks it for that key, unless [`key_access`](#the-overall-pick) is `all`, which ticks everything on a new key, or `none`, which allows no ticks.

- **Choosing**: the person ticks the collections, each as read, or read and change. The key gets only the subkeys of those, so it cannot open any other collection, even if someone steals it.
- **How it opens them**: the person’s browser makes the secret, and seals those subkeys to a key pair that follows from it (see [What a key has](steps/6.md#what-a-key-has)). The host stores the sealed copy and a hash, and never the secret. Each call brings the secret, and the host opens what that call needs in memory and wipes it when the call ends. A stolen disk or backup opens nothing.
- **Changes are signed** with a signing key of the key’s own, which the person’s account allows for those collections only, in a signed text of its own (see [The signed rights](steps/6.md#the-signed-rights)). The history shows that the key made the change, and it can be undone like any other.
- **Queries** have no index to use, so the host opens each doc for that call, up to the [limit for a query without an index](09-data.md#collections-and-queries).
- **Lambdas** that it calls get a [keyed call](#doc-keys-in-lambda-calls). A job’s result is sealed to the key, which can fetch it later.
- **Groups**: ticking a collection also covers the docs of the person’s groups in it. The group’s member list shows who has such a key, and whoever manages the group can refuse them.
- **After a new user or group key**, the key gets the new subkeys the next time the person’s device is online.
- **Revoking it** stops it at once, and the docs it could open get new keys the next time they are written.
- **What Cloudflare can do**: Claude sends the secret and the docs over plain HTTPS, which Cloudflare opens on the way. So it could read them, change them in flight, or keep the secret and use it until the key is revoked. A collection ticked as read cannot be changed with it, though what Claude is shown could still be altered on the way. The host’s small library for scripts seals each request to the host and each answer to the script, as the shell does, so there Cloudflare can neither read nor change anything. Claude cannot do that, because it only sends a fixed key.

## The owner key

One key sits above every account. With it, the owner signs in once and opens everything of theirs, and can get a locked-out person back in, while the host still cannot read an end-to-end doc.

- **Where it is kept**: the owner’s browser makes it when the host is [set up](23-operations.md#setting-up-the-host), and wraps it for each of the owner’s devices and passkeys and for the owner’s recovery key. The host stores only those wraps, which it cannot open.
- **What it opens**: the user key of each of the [owner’s own accounts](07-people-and-permissions.md#the-owners-own-accounts), and of each person with [owner recovery](#owner-recovery) on. That is one wrap for each account, however many docs it has.
- **On a new device**: the owner opens a sign-in link made on another of their devices, or uses a passkey, and every account opens. With every device lost, a synced passkey or the printed recovery key does it.
- **Apps never get it.** Only the shell holds it, and uses it to open one account’s user key at a time. A page still works in one account and gets no key at all (see [The shell](04-ui-pages.md#the-shell)).
- **Making sure it is the owner’s**: the host hands out public keys, so it could try to pass off one of its own. Every invite and sign-in link made on a screen therefore carries a fingerprint of the owner’s public key after the `#`, which browsers never send to the host. A device checks it before it wraps anything, and remembers the key from then on. A new owner key counts only if a device on the owner’s signed device list has signed it.
- **A lost or stolen device**: when the owner revokes one of their devices, the shell makes a new owner key, and new user keys for the owner’s own accounts, in the same step. Every other person with owner recovery on gets a new user key the next time their device is online. Docs get new keys the next time they are written.
- **Losing every way in**: with no signed-in device, passkey or recovery key left, the end-to-end docs in the owner’s own accounts are gone for good. Other people keep theirs. The owner then starts a new owner key, and each person’s device asks them before it trusts it.

### Owner recovery

`encryption.owner_recovery` lets the owner get people back into their end-to-end docs. It follows the [overall pick](#the-overall-pick): on, except with Most private.

- **On**: when a person’s keys are made, their own device also wraps their user key for the owner key. The host is never able to open it.
- **Whether people are told** is a setting of its own (see [Telling people](#telling-people)).
- **Turned on later**: the person’s device adds the wrap the next time it is online.
- **Turned off**: the wrap is deleted, the person’s device makes a new user key, and docs get new keys the next time they are written. The person is asked to save a recovery key first, because nobody else can help them any more.

**Getting a person back in** when they have lost every device:

1. The owner confirms who the person is, outside the app.
2. On the person’s page, the owner presses **Restore their docs**. The owner’s device makes a link with a one-time device key after the `#`, so the host never sees it. It signs that key onto the person’s device list, and seals the person’s user key to it. 2FA can be reset in the same step.
3. The person opens the link on a new device. That device makes its own keys, the one-time key approves it, and everything opens. The owner does not have to be online.
4. The old devices and sessions are revoked, the person is told, and it is recorded in the activity log.

- The link works once, within a day. The one-time key comes off the device list when it is used or the day is over.
- Whoever opens the link first gets the account with its docs, so it has to be sent somewhere that only the person can read.
- **Why the owner has to press something**: if the owner’s device answered requests by itself, a compromised host could ask it for anyone’s keys. The owner’s own accounts need no such step, because the owner’s passkey or sign-in link opens them directly.

### Host escrow

Host escrow goes one step further: the host itself can open the docs, with nobody’s device involved. It is on where `encryption.host_access` is `all`, which is what the [overall pick](#the-overall-pick) sets with Most convenient.

| | Owner recovery only | Host escrow as well |
| --- | --- | --- |
| Who can open the docs besides the person | The owner’s devices | The owner’s devices, and the host |
| Schedules, triggers, webhooks and always-on lambdas | As in [Which mode to pick](#which-mode-to-pick) | Everything works, in every collection |
| Someone lost every device | The owner sends a restore link | The same |
| Someone steals the disk with `secret.key` | The docs stay shut | They can open the docs |

- **On**: the keys that open an account’s collections, and those of each group and shared doc, are also sealed for the host, unless an exempt person is a member. The host can then read, but never sign as a person (see [Host access `all`](steps/5.md#host-access-all)). That is anyone for whom `host_access` is not `all`. Those docs act as host-readable.
- **Exempt people**: any end-to-end doc or group they are in gets no host wrap. When they join one that has it, the wrap is deleted and new keys are made. Whoever adds them is warned first that the host can no longer open it.
- **Turning it on later**: new keys get a host wrap at once. Older ones get it the next time a member’s device opens them, because only a device can unwrap them.
- **Turning it off**: the host wraps are deleted, and each doc gets a new key the next time it is written, so a copy of an old wrap stops working.
- **The host cannot switch it on by itself.** It takes the owner’s signature, like the rest of the [overall pick](#the-overall-pick).
- **Getting someone back in**: with a restore link, as in [Owner recovery](#owner-recovery), which is always on here. A plain sign-in link opens no end-to-end doc.

### Telling people

`encryption.show_recovery` decides whether people see that the owner, or the host, can open their docs. It covers both owner recovery and host escrow, and is `shown` with every [overall pick](#the-overall-pick) until the owner changes it.

- `shown`: My account says who can open the docs besides the person.
- `hidden`: nothing mentions it. Then no page calls a doc end-to-end or says that only its members can open it, so nobody is told something that is not true.
- The [owner’s own accounts](07-people-and-permissions.md#the-owners-own-accounts) never show it, because there is nobody else to tell.
- When someone’s sign-in is reset or their docs are restored, they still get the [notification](08-everyday-management.md#helping-someone-who-is-stuck) that it happened, whatever this is set to.
