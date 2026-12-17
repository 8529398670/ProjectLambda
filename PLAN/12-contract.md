# Contract

## Interface verbs

The host has one fixed set of verbs, like the sandbox runner, and no API versions. The set is worked out in full now, so pages and lambdas never need an update when the host changes inside. Setting up apps, collections, webhooks and the rest of the host happens on the host’s own screens and API, not through these verbs.

| Side | Group | Verbs |
| --- | --- | --- |
| Anyone → lambda | Calls | call (wait for the result), start (get a job ID now), status, result, cancel, stream, describe (what the lambda takes and returns), list my running jobs |
| Lambda → host | Docs | every doc verb in [Data without versions](06-data.md#data-without-versions), except undo |
| Lambda → host | Files | put (a small file in one request), upload in pieces (start, send, finish), get (with byte ranges), list, attach to a doc, detach, delete, restore |
| Lambda → host | Other | call a lambda, get a secret, get a token for a connected account, notify, log, report progress, save its place in a job, send a stream chunk, who called me, was I cancelled, publish to a channel, take, renew and release a lock |
| UI page → host | Session and auth | who am I (user, groups, role, time zone, instance), sign out, can I (permission check), invite by sign-in link, switch instance or group; the session key refreshes by itself |
| UI page → host | Lambdas | the same call verbs as above, limited to the page’s `config.yaml` |
| UI page → host | Schedules and triggers | make, list mine, run now, pause, turn back on, change, delete |
| UI page → host | Docs | every doc verb in [Data without versions](06-data.md#data-without-versions) |
| UI page → host | Files | the same file verbs as a lambda. An upload in pieces can resume, and byte ranges allow lazy loading |
| UI page → host | Keys | encrypt and decrypt a doc in the browser; the key frame unwraps its key locally and never gives it to the page. It goes to the host only for a lambda call that needs it |
| UI page → host | Sharing | share (with an end date if wanted), unshare, list who has access, look up users and groups |
| UI page → host | View links | make, list, stop |
| UI page → host | Drop boxes | make one, add an entry, list the entries (members only) |
| UI page → host | Groups | make, rename, delete, list mine, add and remove people, set what each may do, leave |
| UI page → host | Connected accounts | connect, list mine, disconnect |
| UI page → host | Live | watch a doc, a query or a collection, listen and publish on a channel, presence |
| UI page → host | Notifications | notify, read and change my own notification choices |
| UI page → host | Page | read its own config, deep link to another app’s page, report errors to the host logs |

A UI page is plain files that use these verbs through the host’s client library. The host does not pin a page to any UI framework.

A small file goes up in a single request, and a bigger one in pieces (see [Files](06-data.md#files)).

## Live updates and channels

- **Watching**: a page can watch one doc, a query or a whole collection, and gets each change as it happens, so a screen with many docs needs only one watch. It only hears about docs the person can read. For end-to-end docs the host sends the sealed change, and the key frame opens it and applies the query.
- **Channels** carry short messages that are not saved, such as who is typing. Each channel belongs to a doc or a group. Whoever can read that doc, or is in that group, can listen. Whoever can write to it can publish. No channel is open to everyone.
- **Presence** (who is here now) follows the same rule.
- On an end-to-end doc, the key frame seals channel messages with the doc’s key, so the host cannot read them.
- After a lost connection, a page picks up from the last change it saw. If too much time has passed, it is told to load again.

## Calling contract

The wire format is the contract, not the client library. Every verb is one POST to the host with a JSON body (a lambda call names the lambda), and every answer comes back in the same envelope. These are the exceptions, because each has to carry raw bytes or follow someone else’s format:

- **File downloads and range reads**: a GET with the standard HTTP Range header, answered with raw bytes.
- **File uploads**: a POST with the raw bytes. A small file goes whole, with its name and collection in headers. A piece of a bigger one carries its upload ID and piece number instead. Starting and finishing an upload in pieces are normal JSON verbs, and every answer uses the envelope.
- **Incoming webhooks**: the request and answer follow the outside service’s format (see [Incoming webhooks](11-outside-services.md#incoming-webhooks)).
- **Claude connectors**: these follow MCP, which is JSON-RPC (see [Claude connectors](11-outside-services.md#claude-connectors)).

Rules for every other call:

- A page names a lambda the way its `config.yaml` lists it, never by UUID or URL. The lambda behind a name can move or be replaced, and the page does not change.
- The envelope holds one of three things: a result, a job ID, or an error with a code, a message and a `source` field (`host` or `lambda`) that says which side broke.
- Any HTTP status code can come back, with its meaning from the HTTP spec. Calls stay POST; the codes carry the meaning. The table lists the common ones, not a closed set.

| HTTP code | Meaning |
| --- | --- |
| 200 | OK, result in the body |
| 202 | Accepted, job ID in the body |
| 400 | Bad input |
| 401 | Not signed in, or the key has expired |
| 403 | Not allowed |
| 404 | Not found |
| 409 | Clash: the doc changed since the caller read it, the ID is already taken, or someone else has taken the lock since. The error code says which |
| 410 | Gone: the job’s result has expired |
| 413 | Too big |
| 429 | Too busy, with `Retry-After` |
| 500 | Failed (`source` says host or lambda) |
| 503 | Maintenance mode or a sandbox is not available, with `Retry-After` |
| 504 | Timed out |
| 507 | Out of space: the disk is nearly full, or the person has used up their storage limit |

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
- **Callback**: a `start` can name a callback (a lambda or a signed webhook) that the host calls when the job finishes.
- **Conditional writes**: a doc write can carry the revision it was based on (if-match). If the doc changed since, the write fails with 409.
- **Lists**: every list uses one cursor shape: a page of items plus a `next` cursor, empty at the end.
- **Streams**: every stream uses one format (server-sent events), with the same envelope on each event.
