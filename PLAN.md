# Self-hosted serverless host plan

Dec 15, 2026

## Goal

One host holds the shared parts of every app, so each app is just its lambdas and UI pages. Today each Go or Python web app needs its own database, user cookie and sign-in flow. With the host there is one sign-in for every app, and changes to auth and the rest happen once, in one package. Apps are easier to maintain and to build over time.

- Self-hosted. No Cloudflare or other hosted platform.
- Built once from the team go-webserver skill (Go, Fiber v3, bbolt).
- Every part is swappable. Each part (the sandbox runner, language runtimes, storage) sits behind a small interface, and each choice in this plan is only the default.
- The host is the main package: sign-in, sessions, users, sharing and storage. Lambdas are the core functionality. UI pages hold only what is unique to each app.
- The interface that UI pages and lambdas use to reach the host is stable. When the host changes inside, no UI page or lambda needs an update, because none is pinned to host internals.
- Status: theory only. Nothing is being built yet.
- **Rollout**: get the host working, then build about two new apps on it. Keep improving it with those, and convert the existing apps only once it is ready.

### Building blocks

Each piece is isolated, so it can be reused.

- **Lambda**: stands alone. It does not know which pages or apps use it.
- **UI page**: stands alone. It happens to call some lambdas.
- **App**: a name, an icon, an address and a list of pages and lambdas. It owns nothing, and the same page or lambda can be in several apps.
- **Collection**: a named set of docs and files, such as all the cards in a todo app. It stands alone too, so several apps can use the same data (see Collections and queries).

## Functions

A function is any code that can run, in any language, that you drop in, and the host makes it callable on the web. It is often a whole module, not one file.

- The module holds only the function. UI pages are separate.
- Calls are never open: every call needs a key (session key, API key, scheduled-run key, hook key, view-link key or call key), scoped as in Sign-in and session keys. An outside service that cannot send a key calls through an incoming webhook (see Incoming webhooks).
- If the folder has a standard `Dockerfile`, the host builds the sandbox image from it once per Git tree hash and caches it. With none, the folder runs on a default base image. Either way the host has no per-language build logic.

## Repos and layout

The layout is the contract: no manifest files. A folder with the right shape works, and a folder without it does not. A lambda’s own Dockerfile is allowed and optional.

- **Pages and lambdas have separate parent folders.** Every folder directly inside `pages/` is a page, and every folder directly inside `lambdas/` is a lambda. The host ignores everything else in the repo.

```
my-repo/
  config.yaml          defaults for the whole repo (optional)
  pages/
    todo-board/
      index.html       required
      app.js, style.css, ...
      config.yaml
  lambdas/
    add-card/
      main             required, executable
      Dockerfile       optional
      config.yaml
```

- A folder in `pages/` with no `index.html`, or in `lambdas/` with no `main`, is not imported, and the owner is told why.
- Both repo styles work, with the same layout. A mono-repo has a global watcher that auto-imports each new folder in `pages/` and `lambdas/`. A single repo, which may hold just one of either, can be added on the fly, with an option to watch it for more.
- The entry point of a lambda is always an executable named `main` at the top of the lambda folder, like a Dockerfile’s ENTRYPOINT. A script starts with a shebang line (`#!/usr/bin/env python3`); a compiled lambda is a built binary. The host never knows or maps the language.
- `config.yaml` is the only settings file, and each folder can have one. The one at the top of the repo sets defaults, and each page's or lambda's own overrides them.
- `config.yaml` sets run mode: fresh process per call, or warm between calls. Both are options.
- `config.yaml` marks each lambda sync or async. A sync call waits and returns the result. An async call is for long tasks that do not finish at once: it returns a job ID right away, and the caller gets the status and result from the host later.

### Setting up an app

An app is set up on the host, not in a repo, so it can use pages and lambdas from several repos. It is one more `config.yaml`, which the host keeps. The app's screen on the host edits it as a form or as raw text, and the API can change it too.

```yaml
name: Todo
icon: check
address: todo              # todo.<base domain>
pages:
  /: tools/pages/todo-board
  /reports: tools/pages/todo-reports
lambdas:
  - tools/lambdas/add-card
```

- The form and the raw text are the same file, so a change in one shows in the other.
- The host checks the file before saving it. It refuses a page or lambda that does not exist, an address already in use and two pages on one path, and says which line is wrong.
- Every save keeps the version before it, so a change can be undone.
- The lambdas a page calls come from that page's own `config.yaml`. The app's list is for showing and managing them as part of the app, and gives no access.

## Routes and names

Every lambda gets a UUID that never changes, and the folder path is a readable alias on top. Renames do not break anything, because an old alias keeps working.

- The alias defaults to the folder path, starting with the repo’s name on the host, such as `tools/lambdas/add-card`. A `config.yaml` can override it.
- **Repo names**: each repo has a name on the host, which defaults to its own name and must be unique. If two users both add a repo called `tools`, the second is asked to pick another name. The name belongs to the repo, not to its owner, so passing a repo to someone else changes no alias.
- Names can repeat, but aliases cannot. A clash can come from an override, or from a new folder at a path that is still reserved as an old alias.
- A clash made by hand gives a warning at creation and is blocked. A clash found during an automatic import does not stop the import: the new lambda works by its UUID but gets no alias, and the owner is told to pick one or release the old one.
- **Renames**: the host stores the UUID with the folder path. When a folder disappears and another appears in the same commit, Git's rename detection matches them, and the lambda keeps its UUID and data. If there is no clear match, the new folder is a new lambda, and the owner can link it to the old one on the host.
- **Old aliases**: after a rename, the old alias still points to the same UUID. It stays reserved, so nothing else can take it, until the owner releases it.
- Custom URLs: a user can set a custom path or a custom domain for an app, a UI page or a lambda. The UUID still works, and clashes are blocked the same way.
- **Domains**: the owner sets the host’s base domain in the top-level config.yaml, and no domain is hard-coded. Apps live under subdomains of the base domain by default and share one sign-in. An app can also have its own domain, with one of three modes set per app:
  - **hop** (default): the app stays on its own domain, and sign-in goes through the host with a quick redirect.
  - **forward**: the domain sends people to the app’s subdomain on the base domain.
  - **separate**: the app stays on its own domain, with its own sign-in link and session there. The user record is still the host’s.
- Signing out everywhere, or revoking a device or user on the host, also ends the sessions on every custom domain.
- **Adding a custom domain**: the host gives the user a DNS record to add, and the domain goes live only once the host sees it. This stops someone claiming a domain they do not own. The host then gets and renews the HTTPS certificate by itself.

### Page addresses

An app has one address, and each of its pages is a path on it. The rest of the path says what the page is showing, so every view has its own link:

`todo.example.com/reports/item-asdf/<uuid>/`

- **Clean paths only.** The address never uses `?` or `#` to say what is on screen. The one exception is a view link to an end-to-end doc for someone with no account: its key goes after the `#`, because browsers never send that part to the host (see Modes).
- **Any address can be shared.** The link gives no access by itself. Someone signed in with the right permission sees the same view. Someone signed out signs in first and then lands on that address. Anyone else gets a no-access page, which is the same whether or not the item exists.
- **Finding the page**: the host picks the page with the longest matching path. If the rest of the path names a file in that page's folder, it serves the file. If not, it serves `index.html`, and the client library hands the page the rest of the path.
- **The ID decides.** The readable part (`item-asdf`) is only for people, so a link still works after the item is renamed. The host can see paths, so for an end-to-end doc the address holds only the ID, never its title.
- **Page files on deep paths**: the host adds a `<base>` tag to `index.html` as it serves it, so `style.css` still loads from the page's own folder. The page does not need to know which path it was given.
- `/_host/` is reserved on every address for the client library and the session endpoint.
- A page that is in no app still opens at its own address, made from its UUID.

## UI pages

A UI page is HTML the host serves at a URL. It calls the functions and connects to the right data.

- The host gives each page a small client library that knows which docs the page uses.
- End-to-end docs are decrypted only in the browser, inside the host’s key frame (below).
- Each app gets its own address, so a page in one app cannot read the key of a different app. Pages in the same app share that address and are not isolated from each other: the host treats them as one page, with their permissions combined. A page that needs to be walled off goes in an app of its own.
- **Key frame**: browser storage is separate for each address, so pages cannot share a device key directly. The client library loads a hidden frame from a fixed host address, and only that frame holds the device, user and group keys. A page asks the frame to open or seal a doc and gets the contents back, never a key. The frame checks the page’s address and its permissions first. When a lambda call needs a doc key, the frame makes the call itself.
- **Key frame on a custom domain**: browsers give the frame separate storage there, so it counts as a new device. The sign-in redirect through the host approves it and wraps the user’s keys for it. In separate mode, the user approves it from an existing device.

* UI pages live under `pages/`, decoupled from lambdas. A page's `config.yaml` lists the lambdas it calls and the doc and file collections it uses, each as read or read and write.

- No build steps. The host serves page files as they are, apart from the one `<base>` tag (see Page addresses), and does no transpiling. If the browser runs it, it runs.
- Encryption of uploads happens in the host’s key frame in the browser, following the doc’s mode (end-to-end or host-readable). The page does not pick a crypto library.
- The host serves the client library at a fixed path, so every page gets its fixes with no change to the page.

## Sign-in and session keys

No page is public except through a view link, and there are no passwords by default. Sign-in links set a permanent secure, HttpOnly cookie.

- **Sign-in cookie**: it belongs only to the host’s own sign-in address. It is never set for the whole base domain, so no other site on that domain receives it, such as an older app that is not on the host yet.
- **App cookie**: the first time a person opens an app, a quick redirect through the sign-in address gives that app’s address a cookie of its own from a one-time code, with nothing to click. It works for that app only. The host checks it before serving any page file.
- Both cookies use the `__Host-` prefix, so browsers refuse to share them with another address or let another address overwrite them. Signing out or revoking the session ends both.

- A page calls the session endpoint on its own address. The server reads the app cookie and returns a short-lived key for that session.
- The session key is scoped to only the lambdas and collections in the `config.yaml` files of that app’s pages, and never past what the user may do. A leaked key cannot reach anything else.
- The session endpoint works out which app is asking from its address and the browser’s Origin header, never from the request body, and refuses a request from any other origin. A page cannot ask for another app’s key.
- Injected script could act as the user while on the page, but cannot copy a cookie out. It works like a syscall: the page can only ask.
- Both cookies are Secure, HttpOnly and SameSite=Lax, and every change needs a CSRF token, as in the webserver spec.
- Sign-in is by sign-in link, with optional 2FA (TOTP) and optional passkeys. No passwords by default.
- Session keys are short-lived (minutes), bound to one app and one session, and die when the session is revoked.
- **View-link keys**: opening a view link trades the link ID for a short-lived key with no user behind it. It can only read that one doc through that one page. It cannot call lambdas, unless the person who made the link allowed specific ones; those run with the same read-only access.
- **Call keys**: the host makes one for each lambda call (see Calls). It ends with the call.
- **Hook keys**: the host makes one for each incoming webhook (see Incoming webhooks). It never leaves the host.
- API keys are `<scope>.<id>.<secret>`; the host stores only a hash of the secret.
- Sign-in has guessing limits per address and per account.
- A custom domain in hop mode (see Routes and names) gets its app cookie by the same redirect.

## Threat model

End-to-end encryption protects against a stolen disk, a leaked backup or an operator who looks through stored data. It does not protect against a host that is actively malicious.

- **Served code:** the host serves the client library and the key frame, so a compromised host could send a version that steals keys. Publish a hash of each library release, so a change can be detected.
- **Doc keys in lambda calls:** when a call needs an end-to-end doc, its key and contents pass through the host’s memory on the way to and from the sandbox. They are never stored (see Doc keys in lambda calls), but a compromised host could copy them during the call. Docs that are never passed to a lambda are not exposed this way.
- **Public keys and access:** the host hands out members’ public keys, so it could swap in its own the first time two people share. Members can compare a short safety code, which covers the signed device list, and devices warn when a known key changes. After that, the host cannot add a device, a member or a right to an end-to-end doc, because members’ devices sign those lists (see Signed device and access lists).
- **Old versions:** a host could serve an old but genuine copy of a doc. Each device remembers the newest revision it has seen and warns if it gets an older one. A new device starts from the list its approving device gives it; a device set up from the recovery key has no list, so it cannot tell.
- **Lambda signatures:** the host holds the lambdas’ signing keys, so a compromised host could forge a lambda’s change, but not a person’s. Changes by a lambda are always shown as such.
- **Repo access:** anyone who can push to a watched repo can run code as that lambda. Treat push rights as admin rights on that lambda.
- **Host escrow:** when it is on, the host can open every doc except those an exempt user is in. Anyone who gets both the host’s data and secret.key can open them too.

## Data, keys and E2EE

Each doc and file has its own random key, and the host never stores a key that opens an end-to-end doc, unless host escrow is on. It handles one only in memory, while it carries a lambda call that needs it. Doc keys are wrapped by group keys, group keys for each member’s user key, and user keys for each of their devices (see Key hierarchy). Sharing with one more person is one more wrap.

| Layer | Primitive | What it protects |
| --- | --- | --- |
| Transport | TLS 1.3 | Everything on the wire |
| Doc and blob bodies | XChaCha20-Poly1305 (AEAD), one 256-bit key per doc | Doc contents; the server stores only ciphertext |
| Binding | Associated data = doc ID, revision and algorithm ID | Stops the host swapping one doc’s ciphertext for another, or passing an old revision off as a newer one. Serving an old version as it was is caught by devices (see Threat model) |
| Files | XChaCha20-Poly1305 per piece, each piece bound to file ID and piece index | Large files; pieces decrypt alone, so range reads work |
| Device keys | X25519 + ML-KEM-768 key pair per device, made in the browser, private key never leaves it | Unwraps the user’s key |
| Key wrapping | Hybrid sealed box: X25519 + ML-KEM-768 (X-Wing), then XChaCha20-Poly1305 | User and group keys wrapped for a member’s public key |
| Signatures | Ed25519 per device, and per lambda in each instance | Proves who wrote a change, who may write, and which devices belong to a person; the host cannot forge a person’s |
| Key derivation | BLAKE2b (keyed) | Subkeys from one root key, one per purpose |
| At rest on the host | XChaCha20-Poly1305 with subkeys from `secret.key` (webserver spec) | Host records, sessions, routing metadata; key rotation re-seals |

Every ciphertext starts with a one-byte algorithm ID. A primitive can then be swapped later without a new API version, which fits the one-version rule.

Post-quantum: every wrap to a public key uses a hybrid of X25519 and ML-KEM-768 (Kyber), so a copy of wrapped keys taken now cannot be opened later by a quantum computer. Both parts must break for the wrap to break. This covers giving a group key to a new member, approving a new device, sharing across instances, and drop box entries. Symmetric parts (XChaCha20-Poly1305, doc keys wrapped by a group key, BLAKE2b) are already safe with 256-bit keys. The libraries for each language are in Key libraries below. X-Wing is still an IETF draft, so the algorithm ID covers a later change. Signatures stay Ed25519 for now, and the algorithm ID lets them move to ML-DSA later.

- **Two modes per doc**, set when it is made. The collection sets the default, which is host-readable unless changed:
  - **End-to-end**: only members’ devices hold the key. A lambda sees the doc only when a caller passes its key with that one call. The key passes through the host’s memory to the sandbox and is never stored (see Doc keys in lambda calls).
  - **Host-readable**: the doc key is also wrapped with a host key, so scheduled runs and doc-change triggers can open it. The host can read it, and the doc says so.
- **New devices**: an existing device approves a new one (QR code or sign-in link) and wraps its keys for it. A printed recovery key covers losing every device.
- **Passkeys (optional)**: WebAuthn with the PRF extension gives each passkey a stable secret in the browser, which can unlock the device keys without a password.
- **Removing a member**: see Key hierarchy below. Old revisions stay under the old key.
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

**What `query` does**

- **Filters**: equals, not equal, greater or less than, contains, starts with, and in a list, joined with and/or.
- **Text search** finds words in the fields listed for it.
- It can also sort, count and return only chosen fields, and it pages with the usual cursor.
- **Permissions come first**: results and counts include only docs the caller can read.
- **No index**: a query on a field with no index still works by reading each doc, up to a limit. Past that it fails with an error that names the field to index.
- **One collection at a time.** There are no joins and no SQL. A lambda that needs two collections makes two queries.
- **End-to-end docs**: the key frame runs the same query in the browser and answers in the same shape. The first search on a new device has to download the docs to build its index. A lambda cannot search inside end-to-end docs. When a collection holds both kinds, the client library joins the two sets of results.
- Indexes of host-readable docs are sealed on disk like the docs, and the host opens them in memory to use them.

### Doc keys in lambda calls

A call that carries a doc key is a **keyed call**. Nothing readable from it is written to disk, by these rules:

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
  4. The owner’s device signs the recovery statement (see Signed device and access lists), so the person’s write rights carry over.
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

## Runtimes and dependencies

Each lambda brings its own dependencies inside its image: in its folder, or installed by its `Dockerfile`. The host never installs packages for a language. Image layers are cached by content hash, so lambdas with the same base and dependencies share them on disk.

## Updates

The host reads functions from any Git remote (GitHub is the default), and the Git hash is the version and the checksum. Functions get updated again and again, so the host must know what changed.

- Each folder has its own Git tree hash. The host rebuilds only the functions whose hash changed.
- The hash is Git's own, not the Git host’s. Git computes it from file contents, so the host recomputes it after a pull and compares.
- If the remote changed any file, the hashes do not match.

* The host runs the latest commit by default. A `config.yaml` can pin a lambda to an older commit.
* The host learns of new commits by a push webhook from the Git host, by polling on a timer, or both. Each is configurable per repo.
* Users add repos through a page on the host or by API. Private repos need an access token for that Git host. It is a **host-only secret**: sealed with a subkey of the instance root key, used only by the host to fetch that repo, and never shown again or given to any page or lambda. It should be read-only and limited to that repo where the Git host allows it.

### Safe releases

- Dockerfile builds run inside a throwaway sandbox with limits on time, memory and network, never directly on the host. A build runs code from the repo.
- Every page and lambda has its own live version. A new version takes traffic only after it builds and passes its health check. If it fails, the last good version keeps running and the owner is notified.
- The health check runs the lambda with the sample input under `health` in its `config.yaml`, which must be safe to run at any time. With no sample, the host only checks that the image builds and `main` can be run, so a lambda is never called by surprise.
- A page has no code to run on the host, so its check is that `index.html` is there, its `config.yaml` is valid and the lambdas it lists exist.

#### What goes live together

One broken lambda must not hold back the rest of the repo, and a page must not go live ahead of a lambda change it needs. So the host releases a commit in **sets**, not all at once.

- **A set** is the changed pages and lambdas in one commit that call each other, worked out from the lists in their `config.yaml` files. A changed piece that no other changed piece calls, and that calls none, is a set of its own.
- **A set goes live together, or not at all.** If one piece fails, the whole set stays on its last good versions. Every other set goes live as normal.
- **The owner is told** which piece failed and which ones are waiting for it. The waiting ones are already built, so they go live as soon as a later commit fixes the broken one.
- **Example**: a commit changes the page `todo-board`, the lambda `add-card` it calls, and the unrelated lambda `send-report`. If `add-card` fails, `todo-board` waits with it and `send-report` goes live.
- **Older callers**: a page that did not change, is already open in a browser, or is in another repo will call the new lambda with the old input. So a lambda follows the same rule as the host: it adds fields, and never renames, removes or changes the meaning of one.
- **Rolling back**: one click returns a page or lambda to any earlier commit that is still cached. The host lists what was released in the same set and offers to roll it back too.
- **Staying back**: a piece that is rolled back or pinned stays on that version until the owner lets it follow new commits again. It does not hold up its set. The host warns the owner when a new version of something that calls it is about to go live, and the owner can hold that too.

### Updating the host

An update to the host touches every app at once, so it needs its own steps.

- The host takes a backup before each update.
- Running calls finish first. New calls get 503 with Retry-After until the host is back.
- If the new version fails its health check, the host goes back to the old version and the backup.
- Tests for the calling contract run against each new version before it is released, so an update cannot break existing pages or lambdas unnoticed.

## Calls

A lambda takes JSON in and gives JSON out, not the raw HTTP request. The JSON includes a small context: who called, the call key, any doc keys passed for this call, and the address of the host. By default it goes in on stdin and comes out on stdout, so any language works.

- **Reaching the host**: during a call, a lambda uses the host’s verbs by POST to a local address inside the sandbox, with the call key and the same envelope as everyone else (see Calling contract). The runner carries it to the host: vsock on Firecracker, a local socket on other runners. It needs no entry in the allowed hosts list.
- **Progress, logs and streams** use the same address. Anything on stderr also goes to the logs. Stdout is only for the result.
- **Warm lambdas** read one line of JSON per call on stdin and write one line back, one call at a time. A warm sandbox that has handled a call serves only that same user, in that same instance, so nothing left in memory reaches anyone else. A call that carries a doc key always gets a fresh sandbox, so the key never outlives the call.

- Anything can call a lambda. Lambdas are not tied to particular docs in config; the caller brings the keys.
- Lambdas can call other lambdas, but only through the host, which checks the key and logs the call. A lambda lists the lambdas it calls in its own `config.yaml`, so a page lists only the ones it calls itself. For each call the host makes a new call key: it reaches only the lambdas on that list, and never more docs or rights than the caller had. The one exception is lambda-only docs, such as secrets: a lambda opens the ones that list it, whoever calls. A chain never gets more access than whoever started it. Doc keys go further only if the lambda passes them on. A depth limit stops loops.
- Explicit calls from UI pages are the main path, to keep logic deterministic and declarative. Doc-change triggers (match on plaintext metadata only) are an opt-in option, not something to rest on.
- Scheduled runs have their own API key.
- **Locks**: a lock always expires, after 30 seconds by default, and the lambda can renew it while it works. The host releases it when the call ends for any reason, including a crash. Each lock comes with a number that goes up every time it is taken. A doc write can carry that number, and the host refuses it with 409 if someone else has taken the lock since, so a slow lambda cannot overwrite newer work.
- On failure or timeout, the default is to return the error. Retries and timeout are set in `config.yaml`. Retries reuse the call’s idempotency key, so a call that finished is not run again. A call that crashed partway may run again, so lambdas with outside effects must handle a repeat.
- Big files do not go in the JSON. The caller uploads first through the files verbs (start, send, finish) and passes the lambda a file ID. Storage behind the files verbs is swappable.

### Incoming webhooks

Outside services such as Stripe send their own request format and cannot hold a host key. A lambda can be given a hook address for them.

- The lambda’s owner makes the hook on the host. Its address has a long random ID, and can be replaced or turned off at any time.
- The host turns the request into a normal call: the JSON input holds the method, headers, query and the exact raw body (base64), because signatures are checked against the exact bytes.
- **The lambda checks the service’s signature first**, using its own secret, and stops if it is wrong. The address alone proves nothing. The host has no per-service logic.
- The call runs with a hook key. It acts for the user who made the hook, but reaches only the collections chosen when the hook was made. It can never open an end-to-end doc.
- By default the host saves the call as an async job and answers 200 right away, because most services give up after a few seconds. A hook can be set to wait instead, and then the lambda chooses the status and body. Some services need that for a setup check.
- If the call cannot be queued, the host answers 429 or 503 so the service tries again. Services also send the same event twice at times, so the lambda must use the event’s ID to skip repeats.
- Each hook has its own rate limit and size limit.

## Interface verbs

The host has one fixed set of verbs, like the sandbox runner, and no API versions. The set is worked out in full now, so pages and lambdas never need an update when the host changes inside.

| Side | Group | Verbs |
| --- | --- | --- |
| Anyone → lambda | Calls | call (wait for the result), start (get a job ID now), status, result, cancel, stream, describe (what the lambda takes and returns), list my running jobs |
| Lambda → host | Docs | get, set, delete, list, query, batch write |
| Lambda → host | Files and blobs | read (with byte ranges), write, blob put, blob get |
| Lambda → host | Other | call a lambda, get a secret, log, report progress, send a stream chunk, who called me, was I cancelled, publish to a channel, take, renew and release a lock |
| UI page → host | Session and auth | who am I (user, groups, instance), sign out, can I (permission check), invite by sign-in link, switch instance or group; the session key refreshes by itself |
| UI page → host | Lambdas | the same call verbs as above, limited to the page’s `config.yaml`; schedule a run |
| UI page → host | Docs | get, set, delete, paged list (cursor), query, pick fields, batch write, revisions, undo |
| UI page → host | Files and blobs | chunked upload that can resume, download, range read (for lazy loading), delete, list, blob put, blob get |
| UI page → host | Keys | encrypt and decrypt a doc in the browser; the key frame unwraps its key locally and never gives it to the page. It goes to the host only for a lambda call that needs it |
| UI page → host | Sharing | share, unshare, list who has access, look up users and groups |
| UI page → host | Live | watch a doc, pub-sub channels between users, presence, notifications |
| UI page → host | Page | read its own config, deep link to another app’s page, report errors to the host logs |

A UI page is plain files that use these verbs through the host’s client library. The host does not pin a page to any UI framework.

## Calling contract

The wire format is the contract, not the client library. Every verb is one POST to the host with a JSON body (a lambda call names the lambda), and every answer comes back in the same envelope. There are three exceptions:

- **File downloads and range reads**: a GET with the standard HTTP Range header, answered with raw bytes.
- **File upload pieces**: a POST with the piece as raw bytes, and the upload ID and piece number in headers. Starting and finishing an upload are normal JSON verbs, and every answer uses the envelope.
- **Incoming webhooks**: the request and answer follow the outside service’s format (see Incoming webhooks).

Rules for every other call:

- A page names a lambda by the alias in its `config.yaml`, never by UUID or URL. The lambda behind a name can move or be replaced, and the page does not change.
- The envelope holds one of three things: a result, a job ID (async), or an error with a code, a message and a `source` field (`host` or `lambda`) that says which side broke.
- Any HTTP status code can come back, with its meaning from the HTTP spec. Calls stay POST; the codes carry the meaning. The table lists the common ones, not a closed set.

| HTTP code | Meaning |
| --- | --- |
| 200 | OK, result in the body |
| 202 | Accepted, job ID in the body (async) |
| 400 | Bad input |
| 401 | Not signed in, or the key has expired |
| 403 | Not allowed |
| 404 | Not found |
| 409 | Edit clash: the doc changed since the caller read it |
| 410 | Gone: the job’s result has expired |
| 413 | Too big |
| 429 | Too busy, with `Retry-After` |
| 500 | Failed (`source` says host or lambda) |
| 503 | Maintenance mode or a sandbox is not available, with `Retry-After` |
| 504 | Timed out |

### Rules that keep it at one version

- Both sides ignore fields they do not know. New fields can be added at any time.
- Fields are never renamed, removed, or given a new meaning.
- The host describes itself: one call lists its verbs, limits and features, so a client can check before it uses one.
- `describe` states a lambda’s input and output as JSON Schema, the standard format for describing JSON. The schema is optional and sits in the lambda’s `config.yaml`, so the host answers `describe` without running the lambda. When a lambda has one, the host checks input against it before the call and answers 400 on a mismatch; with none, there is no check. The API docs and MCP tools are made from the same schema.

### On every call

- **Request ID**: every call carries one, and it follows nested lambda calls, so one action can be traced end to end in the logs.
- **Idempotency key**: optional on any call that changes something. A retry with the same key returns the first result if the call finished.
- **Deadline**: the caller can set one. The host passes it, less the time used, to nested calls.
- **Cancel**: a cancel passes down to every nested call.
- **Callback**: an async start can name a callback (a lambda or a signed webhook) that the host calls when the job finishes.
- **Conditional writes**: a doc write can carry the revision it was based on (if-match). If the doc changed since, the write fails with 409.
- **Lists**: every list uses one cursor shape: a page of items plus a `next` cursor, empty at the end.
- **Streams**: every stream uses one format (server-sent events), with the same envelope on each event.

## Sandbox and network

Each lambda runs walled off in a sandbox, and the sandbox is a pluggable runner. The host only asks a runner to run something; Firecracker microVMs are the default runner, and any part can be swapped out. Firecracker is the AWS VM manager behind Lambda, written in Rust on KVM; a VM boots in about 125 ms with a few MB of overhead. Our own test came close to that (see Firecracker in Docker).

- The runner is set per host, with an override in `config.yaml`. Other runners (gVisor, plain containers, a local process for testing) plug into the same interface.

* Firecracker gives a real hardware VM boundary. Its jailer also locks down the VM process.
* Run the host in a Docker container first. Bare metal fits better once it has a machine of its own (Linux with KVM, virtualization on in BIOS).
* **First machine**: the first version shares the current deployment computer with the live apps. It has KVM, 8 threads and 32 GB of memory, but its main disk is 80% full with 88 GB free (Dec 17, 2026), so the project is capped at about 20 GB. Its second drive, mounted at `/mnt/storage`, is unstable and not used: reads and writes on it stalled 20 times in one night. So the top-level `config.yaml` sets a ceiling on the memory and CPU all sandboxes use together, and on the size of the image cache. When the cache is full, the least recently used images go first, never a live version or the last good one. A machine of its own can come later.
* Fresh lambdas get a new sandbox per call. Warm lambdas keep their sandbox between calls from the same user. Both start faster from ready sandboxes (see Keeping lambdas warm).
* The sandbox image is built from the lambda’s Dockerfile, or is the default base image. Docker only builds it; Firecracker boots it as the VM’s disk.
* Local disk is temp scratch only, optional in `config.yaml`. It is gone when the sandbox stops.
* Lambdas reach only hosts allowed in their `config.yaml`. All outbound traffic goes through an egress proxy that checks the hostname, because firewalls see only IPs.

### Firecracker in Docker

Tested on the first machine on Dec 17, 2026, with Firecracker 1.18.0 and a 6.1 guest kernel. The test lambda was a small Python `main`, built from a Dockerfile into the VM's disk and called over vsock. Each VM had 1 CPU and 128 MB, and the container was limited to 2 CPUs and 1 GB.

- **Permissions**: the container needs only `/dev/kvm` and the `kvm` group. It ran as a normal user with every capability dropped, no new privileges, a read-only disk and no network. It must never be given the Docker socket, because that would give it control of the live apps.

| Start | VM ready | Start to answer |
| --- | --- | --- |
| First settings | 627 ms | 780 ms |
| Tuned (serial console and keyboard checks off) | 116 ms | 269 ms |
| From a snapshot | 6 ms | 168 ms |

- These are medians of 10 runs. Python takes about 125 ms of each answer to start by itself, so a lambda that is already started in a ready sandbox or a snapshot should skip that part too.
- One VM used about 60 MB after a call, and five used 288 MB together.
- **Not tested yet**: the jailer, which may need more permissions; outbound traffic through the egress proxy; building Dockerfiles without the Docker socket; and a snapshot with the lambda already started.

### Keeping lambdas warm

The host learns which lambdas are used most, and when, and keeps those ready. This is counting and timing, not machine learning.

- **Ready sandboxes**: the lambda is started and waiting, but has not handled a call or seen anyone’s data, so it can take the first call from any user. After that call, a fresh lambda’s sandbox is thrown away and a warm lambda’s belongs to that user.
- **What it learns**: for each lambda, the time between calls, how long it takes to start, and how much memory it uses. Recent calls count more, so old habits fade.
- **How long to keep one ready**: long enough to cover about 95% of that lambda’s usual gaps between calls, up to a maximum. A new lambda with no history gets 10 minutes after its last call. If the gaps are too long to be worth it, none is kept and the next call starts cold.
- **Starting early**: for a scheduled run or a steady pattern, such as every weekday at 9, the host starts one shortly before.
- **When memory runs short**: the host first drops used sandboxes that are idle, then the ready ones worth least. Worth is how often the lambda is called, times how long it takes to start, divided by its memory.
- **Used sandboxes** stay for 5 minutes after that user’s last call by default.
- **Override**: `config.yaml` can say always ready or never ready. Always ready counts against the owner’s limits.
- **Snapshots (optional, later)**: Firecracker can save a started sandbox to disk and restore it much faster than a cold start. A snapshot is only taken before the first call, so it holds no one’s data. Each restored copy needs new randomness and the right time before it runs. Snapshots use disk, so they count toward the image cache ceiling.

## Users, limits and secrets

The host is multi-user, and portal-style management is built into its main interface, not a separate project portal. It has nested instances, apps and groups. Users can be transferred and things shared, also across instances, and each of these is configurable per item. Users and sign-in links come from the go-webserver template, and each user's repos hang off their account. Lambdas, pages and collections stand alone inside an instance, and an app is only a list that points to pages and lambdas, so any of them can be reused in several apps.

- Each user has limits (memory, running lambdas). The owner or instance admin sets the defaults. A `config.yaml` can ask for more, but never past the user's cap.
- CPU, disk, call rate and job queue length are capped too. When the machine is full, calls wait in a fair queue per user, then get 429, so one busy app cannot starve the rest.
- Secrets (API keys and the like) use the lambda-only mode: host-readable, each with its own key, opened only by the lambdas listed.
- Logs and output are kept by the host and viewable there. Each `config.yaml` caps how long they are kept.

## Taken from the webserver spec

The go-webserver template and the webserver-spec skill already give each app these parts. The host gives them once, to every app, so the plan must keep them.

| Area | What the spec has | What the host does with it |
| --- | --- | --- |
| Roles | viewer < user < admin < instance\_admin, plus the owner above all instances | Same roles on apps, groups, pages and lambdas |
| Instances | One database per instance, owner seat, per-instance limits and overrides | Instances are the top of the tree; apps and groups sit inside |
| Sign-in | Login links, invite links with a PIN, optional passwords, 2FA (TOTP + recovery codes), guessing limits | One sign-in for every app |
| Sessions | Server-side sessions, devices list, revoke one or all others | One sessions screen for every app |
| API keys | `<scope>.<id>.<secret>` keys, role ceiling, rotation, lineage, agent keys (`mint_api_key`), service accounts | Same keys call lambdas; per-app session keys are key-born |
| MCP | `/mcp` JSON-RPC, tools made from the routes | Each lambda can also be an MCP tool, from its describe verb |
| Account data | Copy data between accounts, view links (read-only), mirrors, move an account between instances or servers | Work across every app at once |
| HTTP | CSRF, rate limits, security headers and CSP, request IDs, error pages, paging and bulk routes | The host does this for every call |
| Files | Chunked encrypted uploads with resume, quota, cleanup, copies, soft delete and restore | Backs the files verbs |
| Data | Soft delete, trash and restore, purge, migrations, sealing at rest, key rotation | Same for docs and lambda state |
| Background | Named jobs on a schedule, Jobs screen, signed webhooks with an outbox, activity log with search and redaction | Lambdas’ async jobs and schedules use this |
| Live | Server-sent events, `changes` topics for live screens | Backs watch, pub-sub and presence |
| Ops | Maintenance mode, `/metrics` (Prometheus), health check, scheduled backups, per-instance export and restore, clean stop | One place for every app |
| Config | `config.yaml` + `defaults.yaml`, apply modes, live reload, Settings screen | Host-wide; lambdas and pages keep their own `config.yaml` |
| Frontend | Themes, `language.yaml` (all strings), shortcuts, undo, asset freshness, live reload, page-event tracking, About and announcement | Given to every UI page by the client library |
| Docs | `/api/api.json` (OpenAPI), `api.md`, docs pages | Made for each lambda from its describe verb |
| CLI | `manage` commands, control socket, Docker scripts, portable build, demo mode | One CLI for the host |
| Portal | Portal contract v4, service account, capabilities list, conformance tests | Not kept. The host replaces the portal; no contract for outside apps |

## Taken from ProjectPortal

The host recreates ProjectPortal; it does not integrate with it. The host is one self-contained main interface that controls everything, and each app’s URLs come from it automatically. Every app lives inside, so these features work directly: one user record, no per-app keys, no account matching.

No legacy support is built in. The only exception is temporary tools that move existing apps and their data into the host, and those are removed after the moves.

| Area | What ProjectPortal has | What the host does with it |
| --- | --- | --- |
| Apps | An app is a catalog entry: name, address, description, icon, color, listed or hidden, GitHub link, TodoBoard board link | An app points to UI pages and lambdas, with its own address or custom domain, all in the app’s `config.yaml`. This is the plane that maps an app’s pages to a website |
| Catalog | Add, edit, delete; health check every 5 minutes and Check now; rotate key | Same screen; health comes from the app’s own lambdas and pages, and there are no per-app keys to rotate |
| My projects | Search, personal tags, star, sort by recent or name, Open, Sign in (fresh login link), Join, Leave, own key, Board and GitHub buttons | The home screen after sign-in. Open needs no new link, because the sign-in is shared |
| Access | Each app is open to all by default; switch a person off per app; admins always allowed | Per app, per group |
| Manage app | Accounts on the app (new, guest view-only for a week, role, expiry, login link), invite links, API keys | Same screen, run directly |
| Groups | A group is an instance; creating one makes it in each chosen app; group admin is `instance_admin` everywhere | A portal group becomes a host instance. Inside an instance, groups are sets of people that share apps and docs; sharing across instances is set per item |
| Moves | Move an app instance, a person or one account between groups, journaled so a restart finishes or rolls back | Same, with the journal |
| Directory | Everyone in an instance and their account in each app; refresh hourly; open as someone, set expiry, add an account, see devices and keys | One view; no refresh needed for host apps |
| People | Suggests which app accounts are the same person, with reasons; confirm or Not the same; unplaced and service accounts | Not needed: one user record covers every app. A temporary tool matches old accounts during the moves |
| Account data | Duplicate a person (with or without data), import data from someone, mirrors, account transfer | Works across all apps at once |
| Theme share | One theme sent to every app the person uses | One theme by default |
| Owner | Owner signs in to each app as its owner (`owner_sign_in`); owner 2FA; control keys per app | The owner is the host’s owner |
| Audit | Audit log of what the portal did, per group | The host’s activity log |

## Local development

One command runs the host on a laptop with a folder of lambdas and pages, using the local process runner and test data. Firecracker needs Linux with KVM, so Macs use the local process or container runner for daily work. Firecracker tests run over SSH on a Linux machine with KVM, whose address is set in the config, in a test instance with its own data and with CPU, memory and disk caps, so they cannot disturb the live apps.

- Saving a file reloads the lambda or page.
- One command calls a lambda with sample JSON and prints the envelope and logs.
- The same tests run against the local runner and Firecracker, to catch differences before release.

## Alerts

The host tells the owner when something needs attention. Where alerts go and the limits that set them off are in the top-level config.yaml.

- Alerts cover low disk space, a failed backup or restore test, a failed build, a lambda that keeps failing, and a certificate that did not renew.
- A small check on a different machine watches the host itself, because a host that is down cannot report it.

## Removing apps and users

- Removing an app removes only its `config.yaml`. Its pages, lambdas and data stay, because another app may use them. Each can be removed on its own: removing a lambda stops its schedules and API keys at once, and deleted docs and files stay in the trash until it is emptied.
- If a lambda or page disappears from its repo, it stops being served, but its data is kept.
- **Removing a user**: their access ends at once. Their sessions, devices and running jobs stop, and every group they were in gets a new key (see Key hierarchy). The host then lists everything they own, with the apps that use it, and an admin decides:

| What they own | What happens |
| --- | --- |
| Docs and files | Passed to another user, or to the trash. An end-to-end doc can only be passed on by a device that can open it, or by the host when host escrow is on |
| Repos, with their lambdas and pages | Passed to another user, keeping their UUIDs, aliases and data. If nobody takes them, they stop being served and their data is kept. They keep running until the admin decides |
| Collections they manage | Management passes to another user, or to the instance admin if nobody is chosen. The docs inside follow the first row |
| Git access tokens | Deleted. The new owner adds their own, and a private repo gets no updates until then |
| Schedules and incoming webhooks | Paused at once, because they run with that user’s rights. The new owner turns each one back on, and it then runs with the new owner’s rights |
| API keys | Revoked at once and never passed on. Service accounts belong to the instance, so their keys keep working |
| View links they made | Stopped at once |

- A user can export their own docs and files at any time, as a readable export (see Backups and recovery). End-to-end docs are decrypted in their browser.

## Backups and recovery

Every app now depends on one machine, so a full restore to a new machine must be a tested routine.

- Backups go to a different machine, set in the top-level config.yaml, encrypted, at least once a day. They cover the databases, files, config and the list of repos with their commits.
- secret.key is backed up separately from the data. Without it, host-sealed records cannot be opened.
- The default is to keep 7 daily, 4 weekly and 12 monthly backups. This can be changed in the config.
- The key that opens backups is kept with the copy of secret.key, not on the backup machine, so someone who takes over that machine cannot read them.
- A scheduled test restores the latest backup into an empty host and checks that it starts.
- Targets: at most 24 hours of lost data and at most 4 hours of downtime. The scheduled test also measures how long a restore takes, and the owner is alerted if it goes past the target.

### What encryption does not cover

End-to-end encryption stops other people reading a doc. It does not stop the doc being lost, deleted, overwritten or damaged, so end-to-end docs need backups like everything else.

- The host backs up end-to-end docs as ciphertext with their wrapped keys. It never needs to open them.
- A backup cannot replace a lost key. If nobody with access to a doc has a working device or a recovery key, the doc is lost even with a good backup, unless host escrow was on. The app asks each user to save a recovery key before they make their first end-to-end doc.

### Restoring

- The owner can restore the whole host, one instance, one app’s data, or one doc or file. Single docs come from revisions or the trash first, and from a backup only if those are gone.
- **No access comes back**: removed members, revoked devices and keys, and purged docs must stay gone after a restore. The host copies a list of these to the backup machine as they happen, and applies it before the restored data goes live. Everyone signs in again after a full restore.
- **Older revisions**: a restore brings back older versions, which devices normally warn about (see Threat model). After a restore, each device says so, gives the date of the backup, and asks the user once to accept it.

### App export and import

Every app can be exported to one file and imported again, on the same host or a different one. The host does this for every app, so apps need no code for it. It is for moving, copying or archiving an app; host backups are for disasters.

**What is in the file**

- The app’s own `config.yaml`, and its pages and lambdas with their UUIDs, aliases, `config.yaml` files, and code at the exact commit.
- The collections those pages list, with their settings, docs and files, plus lambda-only docs that list those lambdas (except secrets), with revisions, groups and shares. An app owns no data, so the export screen lists these collections first and marks any that another app also uses.
- Schedules, which are imported switched off.
- Never sessions, API keys or sign-in links. Secrets are left out and listed by name, so they can be entered again.

**Two kinds of export**

| Kind | What it holds | Who can make it | Where it can be imported |
| --- | --- | --- | --- |
| Sealed (default) | Everything. End-to-end docs stay as ciphertext with their wrapped keys. Host-readable docs have their doc keys wrapped with the export’s own key | An app admin | Any host. End-to-end docs open only for the same people. On a different host their browser counts as a new device, so they approve it from an existing device or use their recovery key |
| Readable | Plain JSON and the original files, for use outside the host. Holds host-readable docs, plus the end-to-end docs that the person exporting can open, which their browser decrypts | An app admin, for docs they can read; any user, for their own docs | Any host, as new docs, or any other software |

- A sealed export is locked with a passphrase or a recipient’s public key. A readable export is not encrypted unless the person chooses a passphrase, and the screen warns them.
- A readable export lists every doc it had to leave out, so nobody takes a partial export for a full one.
- An export is a snapshot from one moment, with a checksum for each item. Large exports run as a job and can resume.
- Exports can be scheduled per app, sealed only, to the backup machine.

**Importing**

- The host checks the file and shows a preview first: what is new, what clashes, which secrets are missing, and which people it cannot match. Nothing changes until the user confirms.
- For each clash the choice is skip, replace, or keep both. Replace makes a backup of the current data first.
- Skip and replace keep the original UUIDs and doc IDs, so links still work.
- Keep both gives the copy new IDs. An end-to-end doc is bound to its ID, so a member’s device must re-encrypt the copy. Until then it shows as waiting.
- On a different host, people are matched by their public key or placed by hand, never by name alone. A person placed by hand gets access to end-to-end docs only when a member shares them again.
- An import goes in fully or not at all. Imported code is treated like code from a new repo: it runs only after the person importing approves it.
- The file format follows the one-version rule: fields are only ever added, so an old export can always be imported.

## Build order

Each step works by itself before the next one starts. The wire format, the envelope and the algorithm ID byte are in place from step 1, so later steps add to them and change nothing.

1. **Smallest working host**: sign-in, one instance, one UI page, one lambda on the local process runner, and host-readable docs. Done when the page signs in, calls the lambda, and the lambda reads and writes a doc.
2. **Repos and releases**: import from Git, Dockerfile builds, health check, rollback, renames, daily backups with a restore test, and app export and import for host-readable docs. Building runs only trusted repos until step 3.
3. **Firecracker**: the default runner, the egress proxy, and limits per user. Done when the same tests pass on both runners.
4. **End-to-end encryption**: the key frame, device approval, groups, access modes, recovery keys, export and import of end-to-end docs, then host escrow.
5. **Full management**: several instances, custom domains, catalog, sharing across instances, and alerts.
6. **Moving existing apps**: one app at a time with the temporary tools, starting with the smallest. Each old app stays up until its replacement is checked.

## Later

- WebAssembly for many functions is a goal, but later. It plugs in as another runner.
