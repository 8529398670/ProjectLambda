# Contract

## Interface verbs

The host has one fixed set of verbs, like the sandbox runner, and no API versions. The set is worked out in full now, so pages and lambdas never need an update when the host changes inside. Setting up apps, collections, webhooks and the rest of the host happens on the host’s own screens and API, not through these verbs.

| Side | Group | Verbs |
| --- | --- | --- |
| Anyone → lambda | Calls | call (wait for the result), start (get a job ID now), status, result, cancel, stream, read a job’s log, describe (what the lambda takes and returns), list my jobs (running and finished) |
| Lambda → host | Docs | every doc verb in [Data without versions](09-data.md#data-without-versions), except going back to an earlier copy. Only an [always-on lambda](17-calls-and-jobs.md#always-on-lambdas) can watch |
| Lambda → host | Files | put (a small file in one request), upload in pieces (start, send, ask which pieces arrived, finish, cancel), get (with byte ranges), get details (name, size, type) without downloading, list, rename, attach to a doc, detach, delete, restore, delete for good, list the trash. Small copies of a picture can go up with it, and `get` can ask for one |
| Lambda → host | Calls | the same call verbs as anyone, limited to the lambdas in its `config.yaml` |
| Lambda → host | Schedules | make one for the caller, and list, change or delete the ones it made (see [Schedules and triggers](17-calls-and-jobs.md#schedules-and-triggers)) |
| Lambda → host | People | who called me (user, name, picture, groups, role, time zone, instance), can I (permission check), look up users and groups, as far as the caller can see them |
| Lambda → host | Other | get a secret, get a token or a key for a connected account, notify, log, report progress, save its place in a job, send a stream chunk, was I cancelled, publish to a channel, take, renew and release a lock. For an always-on lambda also: listen on a channel, and say it is still alive |
| Lambda → host | Public sites | start an update, add a file, a part, a redirect or a file that is in the host, remove, finish now or at a set time, cancel, list what the site has and which updates wait, delete a page from the kept versions. Only for a [site](21-outside-services.md#public-sites) that lists it |
| Lambda → host | Datasets | start a build, finish it, cancel it. Only for a [dataset](09-data.md#datasets) that names it in `built_by`. Any lambda can ask when a dataset it lists was built |
| Lambda → helper | On a person’s computer only | list, read, write and delete files in an approved folder, send a request to an approved address, print, read a file from its own package (see [What it can touch](20-on-your-computer.md#what-it-can-touch)) |
| Lambda → host | Sharing | share and unshare, and say who may send on the doc’s channel, only for docs in a [collection it writes](09-data.md#collections-that-only-lambdas-write) |
| API key → host | Most of what a page has | the same doc, file, call, schedule, trigger, sharing, view link, drop box, group, live, history and notification verbs as a page, and who am I (see [API keys and scripts](#api-keys-and-scripts)) |
| UI page → host | Session and auth | who am I (user, name, picture, groups, role, time zone, instance), sign out, can I (permission check), invite by sign-in link, switch instance; the session key refreshes by itself |
| UI page → host | Lambdas | the same call verbs as above, limited to the page’s `config.yaml` |
| UI page → host | Schedules and triggers | make, list mine, run now, pause, turn back on, change, delete |
| UI page → host | Linked computers | list mine (name, on or off, and what the page’s lambdas may use there), open the screen to link one |
| UI page → host | Docs | every doc verb in [Data without versions](09-data.md#data-without-versions) |
| UI page → host | History | undo, redo, group changes into one action with a label, list actions, read as of a moment, go back to a point, can this be undone (see [Undo and history](12-undo-and-history.md)) |
| UI page → host | Offline | am I online, list my waiting changes, drop one, settle a clash, mark a call to run later (see [Offline](13-offline.md)). The library answers these itself |
| UI page → host | Files | the same file verbs as a lambda. An upload in pieces can resume, and byte ranges allow lazy loading |
| UI page → host | Keys | encrypt and decrypt a doc in the browser; the shell unwraps its key locally and never gives it to the page. It goes to the host only for a lambda call that needs it |
| UI page → host | Sharing | share (to read, add or change, with an end date if wanted), unshare, remove myself, give to someone else, let a lambda write to an end-to-end doc and take that back, list who has access, look up users and groups |
| UI page → host | Copies and mirrors | open the screen to send a copy or offer a mirror of a doc or a group’s docs, ask whether a doc is part of a mirror and whether it can be changed (see [Copies, moves and mirrors](14-copies-and-mirrors.md)) |
| UI page → host | View links | make one for a doc or for a group’s docs, list, stop |
| UI page → host | Drop boxes | make one, make or stop a send link for it, list mine, add an entry, list the entries and delete one (members only), close one |
| UI page → host | Groups | make, rename, delete, list mine, list the members, add and remove people, set what each may do, leave |
| UI page → host | Connected accounts | connect (sign in, or open the screen to enter a key), list mine and the level each key comes from, disconnect |
| UI page → host | Live | watch a doc, a query or a collection, listen and publish on a channel, presence |
| UI page → host | Notifications | notify, list mine, mark as read, read and change my own choices, turn this device on or off (the shell asks the person), send a test |
| UI page → host | Page | read its own config, make a link to a view here or in another app, go to a view (which changes the address), back, forward, hide the shell’s bar, remember small things on this device, report errors to the host logs, open the panel to [report a problem](08-everyday-management.md#reporting-a-problem) |
| UI page → host | Shell | open a link, save a file to the device, print, copy, share with another app, show a message, ask yes or no, ask for a line of text, take a photo, record, scan a code, get the location, follow it and stop, keep the screen on and let it go, fill the screen (see [What the shell does for a page](04-ui-pages.md#what-the-shell-does-for-a-page)) |
| UI page → host | Look and text | read the theme and hear when it changes, get a text, say something to a screen reader, add, list and remove shortcuts (see [Look, text and shortcuts](04-ui-pages.md#look-text-and-shortcuts)) |

A UI page is plain files that use these verbs through the host’s client library. The host does not pin a page to any UI framework.

A small file goes up in a single request, and a bigger one in pieces (see [Files](09-data.md#files)).

### API keys and scripts

A script on any machine can use the host with an API key, for a person or a service account. It posts to the host’s own address, in the same format as everyone else.

- **What it reaches**: whatever the person or service account behind the key can use as a user, in the one instance the key is for. Its maker can limit it to chosen lambdas and collections. The owner can make one that covers several of [their own accounts](07-people-and-permissions.md#the-owners-own-accounts), and each request then names the account.
- **End-to-end docs** open for a key only if its maker [allowed it](10-encryption.md#keys-that-open-end-to-end-docs) and the [overall pick](10-encryption.md#the-overall-pick) permits it. The host’s small library for scripts also seals every request and answer, so Cloudflare cannot read or change them. Plain HTTPS works too, without that protection.
- **Names**: a script has no `config.yaml`, so it names a lambda by its full alias or its UUID.
- **What it cannot do**: anything that needs a browser or a device. That is connecting an outside account, signing out and switching instance.

### Clients outside the host

Some parts of an app cannot be one of its pages, because they live inside another program: a browser extension, an add-in in a word processor, or a program on a computer. Such a **client** uses the same verbs as a script, with a key that the person gives it by pressing one button.

- **The app lists it** under `clients` in its `config.yaml`, with a name, where it runs, and the lambdas and collections it can use, as a page’s own `config.yaml` does. A client that is on no list cannot ask for a key.
- **Connecting**: the client asks the host, opens the host’s address for that and shows a short code. The person signs in if needed, and sees the name of the client, where it runs, the app, what it will reach and the code, which the client shows too. After a yes, the client gets its key, sealed so that nobody on the way can read it. That works once, within 10 minutes, and nobody ever copies a key by hand.
- **The key** is for one person, one app, one instance and one client. It reaches what the app lists for the client and never more than the person can, and it never has admin rights. The person sees it in My account and can stop it at any time. It ends after 90 days without use, like a connector key.
- **From a browser**: the host answers a request from another site only if the request comes from an origin that is listed for a client, and a key is good only from the origins of its own client. It tells the browser so (CORS) for the API at the main address and for nothing else, and never accepts a cookie there.
- **Where it runs** is one or more of these:

| In `origins` | What it is |
| --- | --- |
| `https://addin.example.org` | A web page, such as the panel of an add-in. Its files can be a [public site](21-outside-services.md#public-sites) |
| `chrome-extension://<id>` | An extension in Chrome or Edge |
| `moz-extension` | An extension in Firefox, which has another address in every browser. The key is then tied to the address it was made for |
| `program` | A program or a server that is not in a browser and sends no origin |

- **End-to-end docs** open for it as for any [key that may](10-encryption.md#keys-that-open-end-to-end-docs), with the ticks on the screen where the person says yes. The host’s small library for scripts also runs in a browser, and seals what the client sends.
- **No host inside another page**: the shell still refuses to be [framed](04-ui-pages.md#the-shell). A client draws its own screen, and opens the app in a tab for the rest.

## Live updates and channels

- **Watching**: a page can watch one doc, a query or a whole collection, and gets each change as it happens, so a screen with many docs needs only one watch. It only hears about docs the person can read. The host says which docs changed and nothing of what is in them, and the page’s own read brings the rest, so the same checks hold as for every read. When only what a person may do with a doc changes, their page draws again in the same way.
- **Channels** carry short messages that are not saved, such as who is typing. Each channel belongs to a doc or a group. Whoever can read that doc, or is in that group, can listen. Whoever can write to it can publish. No channel is open to everyone.
- **On a doc that only lambdas write**, nobody else could publish by that rule. So the lambda says who may, with `can_send`, when it makes or shares the doc: `nobody` (the default), `readers`, or the people and groups it names, who must be able to read the doc. Players of a game can then show each other a card being dragged, or how far they are in a race, several times a second and with no lambda call.
	- **A message changes nothing.** What counts, such as a move or a result, still goes through the lambda, which checks it. A page treats a message as something to show and never as a fact.
	- **It goes to everyone who can read the doc**, so nothing hidden belongs in it. The lambda can give one player a doc of their own for that.
	- A viewer or a view link can listen and never send.
- **Who sent it** is added to each message by the host, so nobody can speak for someone else.
- **How many**: one page can send 20 messages a second. Past that the answer is 429, and the library sends only the newest one of each kind.
- **Presence** (who is here now) follows the same rule.
- On an end-to-end doc, the shell seals channel messages with the doc’s key, so the host cannot read them.
- After a lost connection, a page picks up from the last change it saw. Every doc has the number of its last change, so the shell loads only what changed after the last one it saw, however long it was away (see [Coming back](13-offline.md#coming-back)).

## Calling contract

The wire format is the contract, not the client library. Every verb is one POST to the host with a JSON body (a lambda call names the lambda), and every answer comes back in the same envelope. These are the exceptions, because each has to carry raw bytes or follow someone else’s format:

- **File downloads and range reads**: a GET with the standard HTTP Range header, answered with raw bytes.
- **File uploads**: a POST with the raw bytes. A small file goes whole, with its name and collection in headers. A piece of a bigger one carries its upload ID and piece number instead. Starting and finishing an upload in pieces are normal JSON verbs, and every answer uses the envelope.
- **Incoming webhooks**: the request and answer follow the outside service’s format (see [Incoming webhooks](21-outside-services.md#incoming-webhooks)).
- **Public endpoints**: the request and answer are plain HTTP, as for a webhook (see [Public endpoints](21-outside-services.md#public-endpoints)).
- **Claude connectors**: these follow MCP, which is JSON-RPC (see [Claude connectors](21-outside-services.md#claude-connectors)).

From the shell, all of this travels inside the [sealed connection](10-encryption.md#the-sealed-connection), the verb and the status code included, so only the host and the shell see which call it was. The format inside is the same. File bytes are sealed there too. Outside services, Claude connectors and plain scripts use the format as it is.

Rules for every other call:

- **The exact format**, field by field, is in [Wire format](steps/1.md#wire-format), as step 1 builds it. Later steps only add to it.
- **Everything is in the JSON**: the verb, its input, the key, the IDs below and the deadline in a request, and the status and the wait before a retry in an answer. The same call also travels where there are no HTTP headers, such as inside the sealed connection, over vsock and through the [WebAssembly functions](18-sandbox.md#how-it-calls-the-host). Over plain HTTP, the usual headers (`Authorization`, `Idempotency-Key`, `Retry-After`) and the HTTP status say the same thing.
- A page names a lambda the way its `config.yaml` lists it, never by UUID or URL. The lambda behind a name can move or be replaced, and the page does not change.
- The envelope holds one of three things: a result, a job ID, or an error with a code, a message and a `source` field (`host` or `lambda`) that says which side broke.
- Any HTTP status code can come back, with its meaning from the HTTP spec. Calls stay POST; the codes carry the meaning. The table lists the common ones, not a closed set.

| HTTP code | Meaning |
| --- | --- |
| 200 | OK, result in the body |
| 202 | Accepted, job ID in the body |
| 400 | Bad input |
| 401 | Not signed in, or the key has expired |
| 403 | Not allowed: the caller can see it, but may not do this |
| 404 | Not found, or the caller may not see it. The two look the same, so nobody can find out that a hidden doc exists |
| 409 | Clash: the [ID](09-data.md#doc-ids) is already taken (also by a doc in the trash), someone else has taken the lock since, or the first try with this idempotency key is still running. The error code says which |
| 410 | Gone: the job’s result has expired |
| 412 | The doc, or a field the write names, changed since the caller read it |
| 413 | Too big (see [Size limits](09-data.md#size-limits)) |
| 422 | This idempotency key was already used for a different request |
| 429 | Too busy, with `Retry-After` |
| 500 | Failed (`source` says host or lambda). A timeout is a 500 too, with the error code `timed_out` |
| 503 | Maintenance mode or a sandbox is not available, with `Retry-After` |
| 507 | Out of space: the disk is nearly full, or the person or collection has used up its storage limit |

**The host never answers 502 or 504.** Cloudflare [puts its own page in place of both](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/cloudflare-5xx-errors/error-502-504/), and only its Enterprise plan can turn that off, so the caller would lose the envelope. The client library does not rely on the code alone: any answer without the envelope did not come from the host, and means that the host could not be reached or took too long. A 502, 504 or 524 is the usual one. With no answer at all, the library gives the page an error with the code `offline`, which is not an HTTP status.

**Codes for publishing.** `not_a_publisher` is a 403: the app’s file does not name this lambda for the site, or the owner has not said yes yet. `update_running` and `update_waits` are 409: another update is open, or one that waits for its time changes the same.

**Codes for a person’s computer.** A lambda that runs there can also fail with these error codes. They come with 503, except `not_approved`, which is a 403, and `bad_package`, which is a 500. The 503s have no `Retry-After`, so the client library does not try again by itself.

| Error code | Meaning |
| --- | --- |
| `no_computer` | The person has not linked one |
| `computer_offline` | It could not be reached, or did not come back in time |
| `not_approved` | The person has not said yes to that folder, address or printer |
| `bad_package` | The code did not match its SHA-512, twice |

### Standards it borrows

Where a published format already fits, the host uses it and does not invent one. The envelope, the doc verbs, the query filters and the upload pieces are the host’s own, because they fit the encryption and edits by several people at once.

| For | Standard |
| --- | --- |
| Status codes, `Range`, `Retry-After` | HTTP (RFC 9110) |
| Field paths | JSON Pointer (RFC 6901) |
| Dates and times | RFC 3339, with IANA time zone names |
| Repeating schedules | Five-field cron |
| Streams, and picking one up again | Server-sent events with `Last-Event-ID` |
| Retry keys over plain HTTP | The `Idempotency-Key` header, still an IETF draft |
| Webhooks the host sends | Standard Webhooks |
| Notifications to a device | Web Push (RFC 8030, RFC 8291 and RFC 8292) |
| A lambda’s input and output | JSON Schema, version 2020-12 |
| API docs | OpenAPI |
| Claude connectors | MCP |
| Connected accounts | OAuth 2.0 |

### Rules that keep it at one version

- Both sides ignore fields they do not know. New fields can be added at any time.
- Fields are never renamed, removed, or given a new meaning.
- The host describes itself: one call lists its verbs, limits and features, so a client can check before it uses one.
- `describe` states a lambda’s input and output as JSON Schema (version 2020-12), the standard format for describing JSON. The schema is optional and sits in the lambda’s `config.yaml`, so the host answers `describe` without running the lambda. When a lambda has one, the host checks input against it before the call and answers 400 on a mismatch; with none, there is no check. The API docs and MCP tools are made from the same schema.

### On every call

- **Request ID**: every call carries one, and it follows nested lambda calls, so one action can be traced end to end in the logs.
- **Action ID**: on every call that changes something, one for each call. It follows nested lambda calls (see [Actions](12-undo-and-history.md#actions)). The library adds it, and the host makes one if it is missing. A call that belongs to an earlier action names it in `part_of`, and the two are then undone together.
- **Idempotency key**: optional on any call that changes something, as `idempotency_key` in the JSON or the `Idempotency-Key` header. A retry with the same key returns the first result if the call finished, and gets 409 if it is still running. The same key on a different request gets 422.
- **Deadline**: the caller can set one. The host passes it, less the time used, to nested calls.
- **Cancel**: a cancel passes down to every nested call.
- **Callback**: a `start` can name a callback that the host calls when the job finishes: a lambda, or an outgoing webhook. An instance admin sets up an outgoing webhook first, with a name and an address, and the host shows its signing secret once. A `start` can use only its name, so a page cannot send results to an address of its own. The host sends it through the same [egress proxy](18-sandbox.md#sandbox-and-network) that lambdas use, only over HTTPS, and does not follow redirects. So it cannot reach the live apps or anything else on the local network, unless the owner has allowed that address. The webhook’s headers and signature follow Standard Webhooks, so the receiver can check it with a ready-made library and use its ID to skip repeats. A message that is not taken is tried again for a day, and one that the other side refuses holds up no other.
- **Conditional writes**: a doc write can carry the revision it was based on, as HTTP’s `If-Match` does. It goes in the JSON body, so each doc in a batch can have its own. If the doc changed since, the write fails with 412. Changes made [offline](13-offline.md#clashes) use that too, after the shell compared the fields.
- **Lists**: every list uses one cursor shape: a page of items plus a `next` cursor, empty at the end.
- **Streams**: every stream uses one format (server-sent events), with the same envelope on each event.
