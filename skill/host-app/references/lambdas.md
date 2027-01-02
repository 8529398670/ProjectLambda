# Lambdas

A lambda is a folder in `lambdas/` with a `main.wasm`, a `main.js` or a program named `main`. The host starts it for a call in a sandbox of its own, writes one line of JSON to its stdin and closes it, and reads one JSON object from its stdout.

```json
{"input": {"by": "title"},
 "context": {"address": "http://127.0.0.1:7363/_host/api", "key": "…", "request_id": "…", "action_id": "…",
             "deadline": "2026-12-22T17:00:30Z", "lambda": "apps/lambdas/sort-list",
             "caller": {"id": "…", "name": "…", "role": "owner", "time_zone": "America/Los_Angeles"},
             "instance": {"id": "…", "name": "Home", "short_name": "home"},
             "job": {"id": "…", "try": 1, "note": null}}}
```

```json
{"result": {"moved": 7}}
{"error": {"code": "unknown_list", "message": "There is no such list.", "status": 400}}
```

- **Only the answer goes to stdout.** What is written to stderr goes to the log, line by line. For a call with end-to-end docs nothing is logged.
- **An error for the person** has a `code` in lowercase with `_`, one plain sentence, and a `status` from 400 to 499 if the input was wrong. A crash is `lambda_failed`, and the log has the reason.
- **`job` is there only in a job.**
- **`address` and `key` are not there** for a `main.wasm` and a `main.js`, which reach the host in another way.

## The kinds of lambda

| What is in the folder | What it runs in | Choose it for |
| --- | --- | --- |
| `main.wasm` | WebAssembly. It starts in a few milliseconds, with `64MB` if `memory` says nothing | Nearly everything in Rust |
| `main.js` | The same, with an engine for JavaScript | Something short. It calculates slower than Rust, by 20 times or more |
| `main`, alone or with a `Dockerfile` | A virtual machine, which takes about a second to start | Python, other programs such as ffmpeg, threads, files on a disk |

The first two have no folder, no network and no other programs. They reach the host and other sites only with the functions below. `Dockerfile` and `scratch` are not for them.

### A `main.wasm`

`count-words` in the example is one. Copy its `src/host.rs`, which has all that talks to the host.

- **`scripts/wasm.sh`** builds every one whose source has changed, in Docker and with a fixed version of Rust. It writes `main.wasm` and `main.wasm.from` beside the source. Commit both, because the host builds nothing. `host check` warns if the source has changed since.
- **Crates have to build for `wasm32-wasip1`.** Those that open sockets, such as `reqwest`, do not. `serde_json`, `regex`, `jiff` and most that only calculate do. Randomness and the time work as usual.
- **Code that a page runs too** can be a crate in `shared/<name>/`. Name it in `Cargo.toml` with `path = "../../shared/<name>"`, and list it under `shared` in `config.yaml`.

It imports these functions from the module `lambda_host`. A request is one line of JSON with `verb` and `input`, and each answer is the envelope that the host sends, with `status` and a `result` or an `error`.

| Function | What it does |
| --- | --- |
| `start( text , length )` | Sends a request and gives its number. The bytes of a new file follow after the line and a `\n` |
| `wait( request )` | Waits for the next part of the answer, and gives its length. 0 means that there is no more. `wait( 0 )` waits for any of them |
| `which()` | The number of the request that the last part is from |
| `read( to , length )` | Copies that part, and gives how many bytes it copied |
| `pause( request , 1 )` | `wait( 0 )` passes this one over, until it is called with 0 |
| `stop( request )` | Gives up on a request |

Many requests can be open at the same time, and 32 of them are on their way at once.

### A `main.js`

It exports one function, which gets `input` and `context`. What it returns is the `result`. Other files load with `import`, such as `import { list } from "./list.js"`, and there is nothing to build.

```js
export default async ( { id } , context ) => {
	const card = await host.call( "docs.get" , { collection: "cards" , id } );
	const answer = await host.fetch( "https://api.example.com/check" , { method: "POST" , body: card.data.title } );
	if ( !answer.ok ) throw Object.assign( new Error( "The check did not work." ) , { code: "no_check" } );
	return { good: ( await answer.json() ).good };
};
```

- **`host.call( verb , input )`** gives the result of a verb. If the host refuses, it throws a `host.Error` with `code` and `status`. Whoever called the lambda gets that one if nobody catches it, and any error with a `code` of its own.
- **`host.fetch( url , options )`** works like `fetch`, for the sites in `allowed_hosts`.
- **`for await ( const part of host.stream( "files.read" , { file } ) )`** reads a file part by part.
- **What else there is**: the language itself up to modules and `async`, `console` for the log, `setTimeout`, `TextEncoder`, `TextDecoder`, `atob`, `btoa`, and `crypto` with `randomUUID` and `getRandomValues`. There is nothing from Node and no `npm`. `URL`, `Intl` and `crypto.subtle` are not there either.

## The image

This is for a `main`.

| Language | What the folder needs |
| --- | --- |
| Python with only its own library | `main` with `#!/usr/bin/env python3`, executable. No `Dockerfile`. The usual image has Python 3 on Alpine and nothing else |
| Python with packages or programs | The same, and a `Dockerfile`: `FROM python:3.14-alpine3.24`, `WORKDIR /lambda`, `RUN apk add --no-cache ffmpeg` for programs, `COPY . .`, and for packages `RUN pip install --no-cache-dir -r requirements.txt`. Name each package there with its version. `host check --run` and the tests install them on this machine too, but not the programs |
| Go, and Rust that cannot be a `main.wasm` | A `Dockerfile` that compiles it, as `count-words-go` in the example has, and `go.sum` or `Cargo.lock` committed |
| JavaScript with packages from `npm` | `main` with `#!/usr/bin/env node`, and a `Dockerfile` with `FROM node:24-alpine`, `WORKDIR /lambda` and `COPY . .` |

- The image has to hold `/lambda/main`, executable. `ENTRYPOINT`, `CMD` and `USER` are not used.
- `git update-index --chmod=+x lambdas/<name>/main` if Git does not know that it is executable.
- It runs as user 1000, and only `/tmp` (in memory) and `/scratch` can be written. `/scratch` is a disk that is there if `scratch` in `config.yaml` gives its size. Large files belong there.
- A build has 10 minutes, 2 GB of downloads and 4 GB of disk, and reaches only the usual package sites.

## Using the host

A `main.wasm` and a `main.js` name a verb and its input, as above. For a `main` everything is one POST to `address` with `key`, `request_id` and `action_id` from the context, a `verb` and its `input`. The answer has a `status` and either a `result` or an `error`. The module `host` in each example does that. Keep all of it there, so that the rest of the lambda never knows how the host is reached.

| Verb | Input | Result |
| --- | --- | --- |
| `docs.list` | `collection`, `limit` (up to 500), `cursor`, `fields` | `items`, and `next` for `cursor`, empty at the end. `closed` says how many docs this call cannot open |
| `docs.query` | As in a page | As in a page |
| `docs.get` | `collection`, and `id` or `ids` | The doc, or `items` and `missing` |
| `docs.create` | `collection`, `data`, `id` if wanted, and in a host-readable collection `group` and `others_can` | `id`, `uuid`, `revision` |
| `docs.share` | `collection`, `id`, and `seen_by` or `can_send`, only in a [collection that lists the lambda](#collections-that-only-lambdas-write) | `id`, `revision` |
| `docs.set`, `docs.replace` | `collection`, `id`, `fields` or `data`, and `base_revision` and `create` if wanted | `id`, `revision`, `created` |
| `docs.remove`, `docs.delete` | `collection`, `id`, and `fields` for `remove` | `id`, `revision` |
| `docs.trash` | `collection`, and `id`, `limit`, `cursor` if wanted | `items` as they were, with `deleted`, and `next` |
| `docs.restore` | `collection`, `id` | `id`, `revision` |
| `docs.purge` | `collection`, and `id` or `all` | `purged`, and `more` if it has to be sent again |
| `docs.add_to_number` | `collection`, `id`, `field`, `by` | `value`, `revision` |
| `docs.add_to_list`, `docs.remove_from_list` | `collection`, `id`, `field`, `items`, `skip_present` | `revision` |
| `docs.batch` | `changes`: up to 500 of `{"verb": …, "input": …}` | `results`. All or nothing |
| `secrets.get` | `name` | `value` |
| `services.token` | `service` | `token` and `ends_at` |
| `services.key` | `service` | `values` by field, usually only `key`, and `level`: `own`, `instance` or `host` |
| `services.list` | | `items`, as in [pages](pages.md#connected-accounts) |
| `lambdas.call` | `lambda`, `input`, `docs` as `{"cards": ["<ID>"]}`, for end-to-end docs that this call can open and the other one needs, and `progress` if wanted | What that lambda gave |
| `locks.take` | `collection`, `name`, `wait` in seconds | `number`, which goes as `lock` into a doc change |
| `locks.renew`, `locks.release` | `collection`, `name`, `number` | |
| `logs.write` | `level`, `message`, `fields` | |
| `notices.send` | `to`, `title`, `text`, `link`, `urgency`, `doc`, `until`, `tag`, as in [pages](pages.md#notifications). There is no `plain` here | `senders` |
| `schedules.save`, `schedules.list`, `schedules.pause`, `schedules.resume`, `schedules.delete` | As in [pages](pages.md#schedules). Only in a call that a person or their key began, and only for this lambda or one on its list | As in a page |

**A notification from a lambda** has no `plain`, and the host reads it. So say something general, such as "A habit is due", with a `link` to the doc. In a schedule, `"me"` in `to` is the person who made it.

**Code that several lambdas need**, such as the module `host`, can be in `shared/<name>/`. List `shared: [shared/<name>]` in each `config.yaml`, and it is put into the folder of the lambda as `<name>/`.

**A change that clashes**: read the docs, send the changes with the `base_revision` that each had, and start over on the code `changed`, up to three times.

## Files

A `main.wasm` and a `main.js` use the verbs `files.read` and `files.write`:

- **Read**: `files.read` takes `file`, and if wanted `size`, such as `small`, or `from` and `length` for a part of it. The first part of the answer is an envelope with `length` and `type`, and then come the bytes. In JavaScript `host.call` gives all of them at once.
- **Write**: `files.write` takes what the header `Host-File` has below, and the bytes beside it: in JavaScript `host.call( "files.write" , { collection , doc , name , type } , bytes )`.

For a `main` they are not JSON. The address is that of the API with `/file` in place of `/api`, and the key goes in `Authorization: Bearer <key>`.

- **Read**: `GET …/_host/file/<id>`, with `Range` if only a part is wanted, and `?size=small` for a small copy.
- **Write**: `POST …/_host/file` with the bytes as the body, a `Content-Length`, and the header `Host-File`: base64url without `=` of `{"collection": …, "doc": …, "name": …, "type": …}`. The answer's `result` has the `id`.

A small copy of a picture for `size: "small"` in a page is written after it, in the same way, with `"copy_of": <its ID>` and `"copy": "small"` in the header too. In a page the library does that by itself.

The verbs around them, each with the ID as `file`: `files.details`, `files.rename` with `name`, and `files.delete`. `files.list` takes `collection` and `doc` and gives `items`. A deleted file can come back for 30 days (`files.trash`, `files.restore`, `files.purge`). `files.purge` answers `more` if it stopped before all were gone: call it again. What the lambda makes anew each time, such as an export, it deletes with `for_good: true`, so that it does not fill the trash. `docs.create` and `docs.set` take `delete_at`, a time at which the doc deletes itself.

Read and write them in chunks. A file can be larger than the memory. The call needs the doc in `docs`, with `change` to write a file.

## Called with a key

Claude, a script or an app outside the host calls a lambda with an API key. It then opens no end-to-end docs, but `docs.create` works in the collections that the key may change, so a lambda such as `add-card` works on every board. Do not count on what is there already: give a card its place without reading the others, such as by the time. Such a call can also save a schedule. A schedule that it makes there is paused once that key is stopped.

## What it takes and gives

Claude gets a tool for every lambda that a page lists, and scripts can call it too. So each of them says in its `config.yaml` what it is for and what it takes:

```yaml
description: Adds a card to a list of the board, and gives its ID.
input:
  type: object
  properties:
    title: {type: string, minLength: 1, maxLength: 200, description: The text on the card}
    list: {type: string, enum: [todo, doing, done]}
  required: [title]
  additionalProperties: false
output:
  type: object
  properties:
    id: {type: string}
```

- **The host looks at each input first.** One that does not fit is refused with `bad_input`, whoever calls, and the lambda does not start. The field of the error is the place, such as `input.title`.
- **What it gives** is held against `output` only in the check before a release, so give a `health` sample that shows a usual answer.
- **Quote a description that has a comma or a colon in it**, or YAML takes what follows for another key.
- **They are a part of JSON Schema**: `type`, `properties`, `required`, `additionalProperties`, `items`, `enum`, `const`, `anyOf`, `$ref` into `$defs`, `pattern`, and the limits of lengths, numbers and counts. `host check` names anything else. A pattern has no look-around.
- The verb `lambdas.describe` gives all of it to a [script with a key](scripts.md).

## Undo

The docs and files that a lambda changes are part of what the person did, and go back with it. The lambda has nothing to do for that. What it does outside the host, such as sending a mail or adding an event to a calendar, is another matter:

- **Say so** with the verb `run.outside`, without any input, right before it does that. Otherwise an undo takes back the docs and nobody hears that the event is still there. Then the action cannot be undone, and the person is told.
- **Or take it back**: name another lambda under `undo` in `config.yaml`, such as `undo: lambdas/remove-event`. An undo calls it with `{ action , direction , input , result }`: the ID of the action, `undo` or `redo`, and what the first call got and gave. If it fails, nothing is undone. It must stand being called twice.
- **Calls with keys**, so with `docs`, never have their input saved. If they do something outside, they cannot be undone.

## Collections that only lambdas write

For data with rules that a page must not skip, such as a board game, a balance or a score, the owner lists lambdas under `written_by` in the settings of a collection. Then only a call of such a lambda changes anything there, whoever started it. Pages, scripts, other lambdas and the owner can only read, and get `only_lambdas` otherwise.

- **The lambda reads and writes all of it**, and says who else can read a doc: `seen_by` with `docs.create` or `docs.share` is `nobody`, `maker` (whoever started the call), `everyone`, or a list with UUIDs of people and UUIDs or names of groups. Without it the settings decide, which is usually `maker`.
- **Check the rules yourself.** `context.caller` says who called. The host does not know whose turn it is.
- **Hide what somebody must not know** in a doc of its own, because whoever reads a doc reads all of it. A hidden doc gets no ID that tells something: whoever makes a doc with the same ID hears that it is taken.
- **Messages between pages** about such a doc are only for those that `can_send` names: `nobody` (the usual), `readers`, or a list as above of those who can read it.
- **Not through another lambda**: if a listed lambda calls one that is not listed, that one cannot write there.
- **Undo**: taking back docs does not reach them. Name a lambda under `undo` that is listed too and puts things right by the rules. Without one the action cannot be undone.
- **They belong to the collection**, and count for its `storage` and nobody's own. Past that it is `collection_full`.

Say in the README of the repo which settings the owner has to write for it:

```yaml
name: tables
new_docs: {encryption: host-readable, seen_by: nobody}
written_by: [games/lambdas/rook]
```

## Jobs

A job runs for up to `max_run`. Besides the verbs above it has:

| Verb | Input | |
| --- | --- | --- |
| `run.progress` | `done` from 0 to 1, `text` | What the page shows. Once a second is enough |
| `run.save` | `note`, any JSON up to 64 KB | Where it is. After a restart of the host the same job starts again, with it as `context.job.note` |
| `run.cancelled` | | `cancelled`. Look at it between two parts of the work, and end if it is true |
| `run.send` | `chunk`, any JSON | For whoever listens with `host.follow` or `host.stream` |

**On a full disk** a job waits, and runs once something can be saved again. **If no sandbox can be started**, it tries again every 10 seconds, 12 times at most.

**A job can call another long lambda** with `lambdas.call`, also one with `jobs_only`, and gets what it gave, up to that lambda's `max_run`. So a small job can do several steps one after the other, each a lambda of its own. `"progress": [0.2, 0.6]` in the call makes what the other one says of its progress that part of the job's. Meanwhile the waiting one does not count toward the limits of the person. The memory of those that are called has to fit into `sandboxes.nested.memory` together. `run.save` and `context.job` are only for the job itself.

## Lambdas that stay

For a feed that is read every few seconds, a connection that stays open to another service, or a bot. `run: always` in `config.yaml` keeps one copy running for the whole instance. Anything that can wait a minute is a [schedule](pages.md#schedules) instead, which holds no memory in between.

**An admin of the instance switches it on**, on the screen Jobs and schedules, and picks what it can do with each of its collections. Importing it starts nothing. It then acts for that person, so what it writes is theirs, unless the collection is one that [only lambdas write](#collections-that-only-lambdas-write).

It is not called, so it cannot have `timeout`, `retries`, `jobs_only`, `max_run`, `health`, `input`, `output` or anything else about calls. A page talks to it with a doc or with a message on a [channel](pages.md), and it calls other lambdas as usual.

It gets one line of JSON when it starts, `{"context": …, "note": …}`. A `main.js` exports `async ( note , context )` instead. Besides the verbs above it has:

| Verb | Input | |
| --- | --- | --- |
| `always.alive` | | `stop`, and `reason`. Say it every 20 seconds or so: after 60 without it, it is stopped and started again. If `stop` is true, save the note and end within 30 seconds |
| `run.save` | `note`, any JSON up to 64 KB | Where it is. The next start gets it |
| `docs.watch` | `collections`, or nothing for all that it can read, and `after` | A stream of what changes |
| `channels.listen` | `collection`, `docs`: up to 50 IDs | A stream of what pages send there |

**A stream** never ends by itself. Each event is a line that begins with `data: `, followed by JSON. In JavaScript, `for await ( const event of host.stream( "docs.watch" , { after } ) )` gives the events. In another language, read the answer line by line. At most 12 can be open at once.

| `kind` | In | |
| --- | --- | --- |
| `open` | both | The first one. `at` has the place in each collection. Save it in the note |
| `changed` | `docs.watch` | `collection`, `docs` with the `id` of each, `lost` for those that it cannot see any more, and `next`, the new place. Get a doc with `docs.get` |
| `message` | `channels.listen` | `doc`, `by` and `message` with `kind` and `data` |
| `left` | `channels.listen` | `doc`, which is gone or closed to it |
| `missed` | `channels.listen` | There were more messages than it took, and some are lost |
| `stop` | both | `reason`. The same as from `always.alive` |
| `still` | both | Nothing. The connection is there |

**So that nothing is left out**, save the places of `open` and of each `next` as `{"<collection>": "<place>"}`, and give them as `after` at the next start. Without `after` it hears only of what changes from then on.

- **Every end is a failure**, unless it was told to stop: the host starts it again after 1 second, then 2, 4 and so on up to 5 minutes. After five in a row the owner is told. The last line on stderr is shown on the screen, so write there why it ends.
- **Write nothing on stdout.** That ends it too.
- **A new version** runs in the test instance for 30 seconds before it goes live. It has to say that it is alive there, with empty collections and no note. Its `allowed_hosts` are open then, so another service sees a second connection for that time.
- **It sees nothing end-to-end**, and cannot add to such a collection either.
- **It holds its `memory` all day.** The owner sets how many can be on and how much they get together, 5 and 1.5 GB unless changed. A `main.wasm` or `main.js` needs the least.
- **What changes every few seconds** is better sent on a channel or kept in one doc than saved as new docs.

## Webhooks that come in

The owner makes an address for a service on the screen People, and picks the lambda, the collections and what it can do there. The lambda gets what was sent as its `input`:

```json
{"method": "POST", "headers": {"content-type": "application/json"}, "query": "a=1", "body": "<base64>"}
```

- **Names of headers are in lowercase**, and one that came more than once is joined with `, `. Cookies and the address of the sender are left out.
- **Check the signature first**, against the bytes of `body` as they are. The address alone proves nothing. The key is a secret of the instance, from `secrets.get`.
- **A service sends the same event twice at times.** Use its ID as the `id` of the doc. A second `docs.create` then makes no second doc.
- **The host has answered already** when the lambda runs, as a job. If the webhook is set to wait, the lambda has 25 seconds and gives `status`, `type` and `body`, each only if wanted. A `status` of 300 to 399, 502 or 504 is not passed on.
- **If it can only add**, `docs.create` is the one doc verb that works, also in an end-to-end collection. The answer is the same if the ID is taken, and then nothing is saved. The same goes for a schedule that can only add.
- **At most 200 jobs of one webhook** wait or run. After that the host answers 503, and the service has to try again.
- **`caller` has the role `webhook`** and no name.

Two usual kinds of signature, in Python:

```python
import base64
import hashlib
import hmac
import time


def is_standard( secret , headers , body ):
	"""Checks a signature as Standard Webhooks says. The secret begins with whsec_."""
	name , at = headers.get( "webhook-id" , "" ) , headers.get( "webhook-timestamp" , "" )
	if not at.isdecimal() or abs( time.time() - int( at ) ) > 300:
		return False
	key = base64.b64decode( secret.removeprefix( "whsec_" ) )
	signed = hmac.new( key , f"{name}.{at}.".encode() + body , hashlib.sha256 ).digest()
	good = b"v1," + base64.b64encode( signed )
	given = headers.get( "webhook-signature" , "" ).split()
	return any( hmac.compare_digest( good , one.encode() ) for one in given )


def is_github( secret , headers , body ):
	"""Checks a signature as GitHub sends it."""
	good = "sha256=" + hmac.new( secret.encode() , body , hashlib.sha256 ).hexdigest()
	return hmac.compare_digest( good.encode() , headers.get( "x-hub-signature-256" , "" ).encode() )
```

`body` is `base64.b64decode( input[ "body" ] )`. Services such as Stripe have a way of their own, which their documentation says.

## Other sites

List each in `allowed_hosts`. Everything goes through the proxy in `HTTPS_PROXY`, which the usual libraries of each language follow by themselves. Another site gets a 403 that names the setting. One call can have 128 connections open at once, and each one more gets a 503. On a Mac nothing is refused, so `host check` and the log of the host show what is missing.

### Any public site

A lambda that starts from an address which a person gives, such as a link to a picture or a video, says `allowed_hosts: any`. It reaches every public site on ports 80 and 443, and the host gives it nothing to carry out: no collections, secrets or other lambdas, and not who is calling. So make it a small one that only fetches, and let the page or another lambda do the rest.

Its caller can name one doc for the files that it brings:

```js
const { name } = await host.call( "lambdas/fetch" , { address } , { into: { collection: "videos" , doc: id } } );
```

`host.start` takes the same option, and so does a lambda in the `input` of `lambdas.call` and `lambdas.start`. The lambda saves its files as usual, but without `collection` and `doc`. It can read back what it brought in this call, and it sees nothing else of the doc. It can also use its scratch disk, `logs.write`, and in a job `run.progress`, `run.save`, `run.send` and `run.cancelled`.

Two of these calls run at a time, each with 4 GB of traffic and 20 connections at most, so start long work as a job. A view link cannot use one. Until the host knows its own public address, a call fails with `home_unknown`, and jobs wait.

## Connected accounts

A lambda can use what the person has at another service, such as an account at Google, or a key of theirs. The owner sets the service up in the `config.yaml` of the host. The lambda lists it:

```yaml
accounts:
  google: [https://www.googleapis.com/auth/drive.file]   # what it wants to be allowed there
  hugging_face: key                                      # a service with a plain key
```

- **Ask for a token each time**, with `services.token`. The host renews it, and it works for at least a few minutes. Never save one, or put one into an answer.
- **`needs_connect`** says that the person has not connected it, has not allowed this app to use it, or allowed less than the list says. `details.missing` has what is missing. Let the page call `host.services.connect`, which only a person can answer.
- **`service_limit`** says that the key was given out as often as its daily limit allows. `retry_after` is the time until midnight UTC. **`service_failed`** says that the service did not answer, so try again later.
- **It reaches the addresses of the service** beside its own `allowed_hosts`, and the person sees both before they say yes.
- **In a schedule** it works for the person who made it. Through a link for visitors there is no account, so it does not work.

## Public sites

A lambda can publish a website that everybody can read, such as a blog. Its files are finished: no lambda runs when somebody opens it, and it stays up while the host is updated. The app lists the site:

```yaml
sites:
  blog:
    address: https://blog.example.com
    published_by: [apps/lambdas/publish]
```

In `setup/<app>.yaml` the address is a placeholder such as `https://slides.example.com`. The owner writes their own there, adds it to the tunnel for the port of the site server, and says yes under Public in the settings. Before that, and after a change here, `sites.begin` gives `not_a_publisher`, so let the page say that the owner has to allow it. After that yes, the host also asks each person once if what they publish comes from end-to-end docs.

An update shows as a whole or not at all:

```python
update = host( "sites.begin" , { "site": "blog" , "wait": 30 } )[ "update" ]
host( "sites.put" , { "update": update , "items": [
	{ "path": "index.html" , "text": "<!doctype html><!--part:menu--><h1>Hello</h1>" } ,
	{ "part": "menu" , "text": "<nav>…</nav>" } ,
	{ "path": "photo.jpg" , "file": file_id } ,
] } )
host( "sites.redirect" , { "update": update , "from": "/old.html" , "to": "/" } )
host( "sites.finish" , { "update": update } )
```

- **An item** has a `path` or a `part`, and one of `text`, `data` (in Base64) and `file` (the ID of a file in the host). `"unlisted": true` keeps a page away from search engines.
- **A part** is put in wherever a page has `<!--part:menu-->`. Use one for what is on every page, so that a new menu is one change and not a thousand.
- **What an update does not name** stays as it was. `sites.remove` takes `update` with `paths` and `parts` away.
- **Only one update is open at a time.** `sites.begin` waits up to `wait` seconds for the other one, and then gives `update_running`. One that nobody finishes ends after 15 minutes. Use `sites.cancel` with `update` if something goes wrong.
- **At a set time**: `sites.finish` takes `at`, a year from now at most. Until then `sites.list` has it under `waiting`. Another update that changes the same paths gets `update_waits`, unless it names the first one in `replace` of `sites.begin`.
- **Whether it can be seen**: `sites.finish` answers with `is_visible`. It is false for one that waits for its time, and if the disk of the host did not take the change. Then visitors still see the site as it was, also what was taken down, until the host could write it. It goes on trying.
- **Limits**: 20,000 files, parts and redirects in a site, and 1,000 marks for parts in a page.
- **Taking something down for good**: remove it, finish that update, and then call `sites.forget` with `site` and `paths`, which takes it out of the older versions too. Otherwise going back to one of them brings it back.
- **Paths** have letters, digits, `-`, `_`, `.` and `/`. `/about/` is `about/index.html`, and `404.html` is shown for what is not there. A kind of file that browsers do not show is a download.
- **Scripts** have to be files of the site. What is written into a `<script>`, or into an attribute such as `onclick`, does not run. Styles can be in a page or in a file.
- **Only somebody who may change things** can publish, also through a schedule. Viewers get `read_only`.
- **In a test** the host has no `https`, so the app needs a file of its own, such as `tests/setup/<app>.yaml`, with `address: http://localhost:7364`. Name that one in `tests/playwright.config.js`. The test opens `/_host/sites`, presses "Look at it" and "Allow", and at the first time that something is published it presses `#ask-yes` outside the frame. The site shows an update within a second or so after `sites.finish`.

## Many calls in a row

`run: warm` keeps the program for the next call of the same person, for a lambda that is slow to load. It then has to read one line for each call and write its answer as one line, until stdin ends. Do this only if a measurement says so, and never for one that works with end-to-end docs, which always get a new one.

## Tests

`tests/lambdas.py` runs any lambda against a pretend host, with docs, files and jobs. `ProjectLambda/scripts/run.sh call <repo> lambdas/<name>` gives one of them the call that is on its stdin. `health` in `config.yaml` is an input with which each new version is called before it goes live, in an instance of its own with empty collections. So it has to work without any docs.
