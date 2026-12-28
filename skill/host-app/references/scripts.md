# Scripts that use the host

A script, a cron job or a program on another machine works with the docs, files and lambdas of the host with an **API key**. The owner or whoever it is for makes one under My account, My keys. The screen shows it once, with a button that copies a file for scripts:

```json
{"address": "https://…", "fingerprint": "…", "key": "…"}
```

Never ask for that file or print what is in it. The script reads it from a place that only its user can read (`chmod 600`), and it never goes into Git.

## Which way

| From | Use |
| --- | --- |
| Node 22 or later, or a page of another program | The library, `lib/script.js` |
| A shell script, or any other language | `host call`, which needs only the program of the host and `curl` |
| Somewhere that has neither | Plain HTTPS: `POST <address>/_host/api` with `Authorization: Bearer <key>` and `{"verb": "…", "input": {…}}` |

The first two seal everything for the host with that fingerprint, so nobody on the way reads or changes it. With plain HTTPS Cloudflare could read it.

## The library

`host script-library > script.js` writes it, and a host serves it at `/_host/lib/script.js`. It is one file that needs nothing else.

```js
import { readFile } from "node:fs/promises";
import { connect } from "./script.js";

const host = await connect( JSON.parse( await readFile( "key.json" , "utf8" ) ) );
for ( const card of await host.docs.list( "todo/cards" ) ) console.log( card.id , card.data.title );
await host.docs.create( "todo/cards" , { title: "From a script" , list: "todo" } );
const file = await host.files.put( "todo/cards" , id , new Blob( [ bytes ] , { type: "image/png" } ) , { name: "chart.png" } );
const { blob } = await host.files.get( file.id );
const answer = await host.call( "repo/lambdas/add-card" , { title: "One more" } );
for await ( const event of host.follow( await host.start( "repo/lambdas/long" , {} ) ) ) console.log( event );
```

- **`docs`, `files`, `call`, `start`, `follow` and `stream`** are those of [pages](pages.md), but nothing is live or offline, and there is no undo by keys of the keyboard. `host.send( verb , input )` uses any other verb that a key may use.
- **It tries again by itself** when the line breaks or the host starts again, and nothing is done twice.
- **An error** is a `HostError` with `code`, `message` and `details`.
- **A key for several accounts** needs `account` in `connect`, or `host.forAccount( id )`.

## An app that runs elsewhere

A browser extension, a panel in another program or a program on somebody's computer gets a key of its own, with one press by the person who uses it. The app lists it in `setup/<app>.yaml`:

```yaml
clients:
  extension:
    origins: ["chrome-extension://abcdefghijklmnopabcdefghijklmnop", moz-extension]
    collections: {todo/cards: write}
    lambdas: [apps/lambdas/add-card]
```

`origins` says where it runs: `https://addin.example.org` for a web page, `chrome-extension://<id>` for Chrome and Edge, `moz-extension` for Firefox, and `program` for what is in no browser. A `key` in the manifest gives an extension of Chrome the same ID everywhere.

```js
import { ask , connect } from "./script.js";

const asked = await ask( { address: "https://lambda.example.com" , app: "todo" , client: "extension" } );
show( asked.code );
await chrome.tabs.create( { url: asked.link } );
const key = await asked.key();
await chrome.storage.local.set( { key } );
const host = await connect( key );
```

- **Show the code** beside the button. The person sees the same one on the host's page, and says yes there.
- **`key()`** waits for that. It fails with `refused` after a no, and with `not_found` after 10 minutes. Start again then.
- **Keep the key** in `chrome.storage.local`, or in a file that only its person can read. Never give it to a content script: let that one send a message to the background part, which talks to the host.
- **It reaches** what the app lists for the client and what was ticked, and works only from the place it was made for. After 90 days without use it ends, and `connect` fails with `key_ended`: ask again.
- **The manifest** needs no `host_permissions` for the host. Bundle `script.js` into the extension.

## The command

```sh
echo '{"collection": "todo/cards", "limit": 5}' | host call docs.list --with ~/.config/todo-key.json
```

The result goes to stdout as JSON. An error goes to stderr as `<code>: <message>`, with exit code 1. `--account <id>` is for a key for several accounts. It refuses a file that others on the machine can read.

## With a key that only reads releases

- `host releases --wait --with <file>`, in a repo after its push, says whether all of the newest commit is live.
- `host check <folder> --with <file>` also looks at the names of lambdas in other repos.

## What a key opens

What was ticked for it, and never more than its account can do at that moment. End-to-end docs open too, if the key was made in a browser that opens them. `closed` in the answer of `docs.changes` counts docs that it could not open: whoever made the key has to open the host once, so that their browser seals what is new for it.
