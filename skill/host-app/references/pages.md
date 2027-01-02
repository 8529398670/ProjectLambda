# Pages

A page is a folder in `pages/` with an `index.html`. Its name has lowercase letters, digits, `-` and `_`. The host serves the files as they are. There is no build step, and none should be added.

```
pages/notes/
  index.html
  app.js          a module, so that errors in the log say where they came from
  style.css
  language.yaml   every text
  config.yaml     what the page may use
  vendor/         code of others, with its license named in the README
```

It runs in a locked frame inside the host's shell, which draws the bar: Home, back, forward, the app's name, and a menu with the shortcuts, the look and the account. A page draws none of that. One that needs the whole window calls `host.bar.hide()`, and then has buttons of its own for `host.back()` and `host.forward()`.

## What does not work in the frame

| Not | But |
| --- | --- |
| A script inside the HTML, `onclick=`, `style=`, `<style>`, `eval`, `innerHTML` with styles | A file of its own. In a script, `element.style.width = …` is fine |
| Scripts from another site | A copy in `vendor/` |
| `localStorage`, IndexedDB, cookies, service workers | Docs, the view, or a variable |
| `alert`, `confirm`, `prompt` | `host.say( text )`, `host.ask( text , { yes , no } )`, which gives true or false, and `host.askText( text , { value , yes , no } )`, which gives the text, or null for no |
| A download link | `host.saveFile` |
| `fetch` to the host | The functions of `host` |
| `location`, `history.pushState` | `host.go` and `host.on( "view" , … )` |

Links to other sites are normal `<a href>` and open in a new tab. Choosing a file with `<input type="file">` and dropping one work as usual.

## The start

```html
<link rel="stylesheet" href="/_host/lib/host.css">
<link rel="stylesheet" href="/_host/lib/pieces.css">
<link rel="stylesheet" href="style.css">
<script src="/_host/lib/host.js"></script>
<script src="/_host/lib/pieces.js" defer></script>
<script type="module" src="app.js"></script>
```

```js
await host.ready;
host.on( "view" , show );
await show();
```

After `host.ready` there are `host.view` (such as `/note/k7`), `host.me` (`id`, `name`, `role`, `time_zone`), `host.app`, `host.instance` and `host.theme`. `host.found` is null, or the `collection` and `id` of the doc that someone chose in the search on Home. Show that doc if the page can.

## Docs

A doc is `{ id , uuid , revision , created_at , changed_at , data }`, and what the app saved is in `data`.

```js
const { id } = await host.docs.create( "cards" , { title: "Milk" } );
await host.docs.set( "cards" , id , { done: true } );              // only these fields
await host.docs.addToNumber( "cards" , id , "count" , 1 );
await host.docs.remove( "cards" , id , [ "due" ] );                // takes fields away
await host.docs.delete( "cards" , id );
const all = await host.docs.list( "cards" , { fields: [ "title" ] } );
const { items , missing } = await host.docs.get( "cards" , [ id ] );
await host.docs.batch( [                                           // all of them or none, also in several collections
	{ verb: "docs.set" , input: { collection: "books" , id , fields: { page: 80 } } },
	{ verb: "docs.create" , input: { collection: "readings" , data: { book: id , pages: 30 , read_on: "2026-12-20" } } },
]);
```

- **`get` with one ID** throws `not_found` if there is no such doc. With a list, `missing` names those.
- **An ID** has 1 to 128 of `A–Z a–z 0–9 . _ ~ -`. One of a deleted doc is taken until that doc is deleted for good, and `create` gives `id_taken`. So where an ID says what the doc is, such as `tick_<habit>_<day>`, do not delete it to take something back, but save that in a field, such as `done: false`. With an ID that the page makes itself, a doc can be shown before the host has answered.
- **Deleting is not the end**: a deleted doc is in the trash for 30 days, with its files. The host has a screen for that, so an app needs none. For a button of its own there are `host.docs.trash( "cards" )`, `restore( "cards" , id )` and `purge( "cards" , id )`, which deletes for good.
- **Earlier states**: `host.docs.copies( "cards" , id )` gives `items` with `data`, `revision` and `kept_at`, and `goBack( "cards" , id , revision )` brings one back. What one person saves within five minutes becomes one state. In an end-to-end collection, `is_doubtful: true` marks one that was signed by somebody who may not change the doc any more, such as an API key that was stopped, a device that was removed or somebody who can only read now. The host asks the person before it brings that back, and a no gives `not_allowed`.
- **A doc that deletes itself**: `{ delete_at: "2026-12-31T00:00:00Z" }` in the options of `create` or `set`, and `null` takes it back. If all docs of a collection should, the owner sets `delete_after` for it.
- **A field inside another** is written as a path: `"/address/city"`.
- **Linked instances**: the owner can link two instances, and then a page has the docs and groups of both in one view. Each has `instance`, the short name, which is only there then, so show it if it is. A change goes where the doc is, and a new doc to the instance of its `group`, or else to the one that is open. One `batch` or lambda call for docs of both gives `two_instances`. To mean one of them, give `instance` in the options; `no_instance` says that the page does not reach it. If both have a doc with the same ID that somebody chose, such as `settings`, a list has only that of the open instance. `instance: "*"` in `docs.list` or `docs.query` gives both, and a change of the other one then has to name its `instance`. The person has another account in each: `host.send( "people.me" , { instance } )` gives it. A schedule is made where its doc is, with `instance` in `schedules.save`, `list` and `delete`. An app needs no code for any of this.
- **A doc has 1 MB at most, a batch 500 changes.** What gets larger is a file.
- **`base_revision`** in the options makes a change fail with `changed` if someone else was first. Without it the last one wins, field by field, which is right for a choice or a tick, and not for a [text that people type](#text-that-people-type).
- **A day** is saved as `2026-12-20`, and a moment as `new Date().toISOString()`. Today for the person is `new Date().toLocaleDateString( "sv-SE" , { timeZone: host.me.time_zone } )`. Show a day or a month with `Intl.DateTimeFormat` and `timeZone: "UTC"`, or it can be the one before.
- **Order**: for lists that people sort by hand, save a number and put a moved one halfway between its neighbors.

`host.docs.query` finds, sorts, counts and adds up:

```js
const { items , next , count , totals } = await host.docs.query( "cards" , {
	where: { and: [ { field: "list" , op: "in" , value: [ "todo" , "doing" ] } , { field: "done" , op: "is" , value: false , if_missing: false } ] },
	search: { text: "oat milk" , fields: [ "title" , "note" ] },
	sort: [ { field: "due" } , { field: "title" , descending: true } ],
	limit: 50 , cursor: "" , count: true,
	totals: { group_by: [ { field: "due" , by: "month" , time_zone: host.me.time_zone } ] , values: [ { field: "hours" , give: [ "sum" , "average" ] } ] },
});
// totals: [ { group: [ "2026-12" ] , count: 7 , values: [ { field: "hours" , count: 6 , left_out: 1 , sum: 12.5 , average: 2.0833 } ] } ]
```

The groups come sorted, the smallest first, and `left_out` counts the docs without a number there. `by` can be `day`, `week`, `month` or `year`, and the field is then a date such as `2026-12-20` or a moment such as `created_at`.

The conditions are `is`, `is_not`, `over`, `under`, `at_least`, `at_most`, `contains`, `starts_with`, `in` and `is_missing`, with `and` and `or` around them. Everything can be left out. Search does not care about case or accents. For end-to-end docs the browser does all of it itself, so it works the same and needs no index.

## Other people

A new doc is its maker's alone, unless the collection says something else. Its settings are not in the repo: the owner writes them on the Collections screen of the host, so an app that shares by itself with groups needs none of them. There `new_docs` takes `seen_by: group` or `everyone` with `others_can: read`, `add` or `change`, and `can_add` says who can add docs there.

```js
await host.share( "cards" , id );                                                // the host's screen: who has it, add, take off, give away
const board = await host.groups.create( "Kitchen" , [ { account , can: "change" } ] );
await host.docs.create( "cards" , { title: "Milk" } , { group: board.id } );      // others_can: "read" lets the group do less
const { owner , can , manages , members } = await host.docs.access( "cards" , id );
await host.docs.share( "cards" , id , [ { account , can: "read" , until: "2027-01-31T00:00:00Z" } , { group: board.id , can: "add" } ] );
const found = await host.people.find( "an" );                                    // { kind: "person" or "group" , id , name }
```

- **What the person cannot open** fails with `not_found`, the same as what is not there. When the view of the page is about such a doc, the host offers by itself to ask for access. A page that has its own screen for it can have a button with `host.askForAccess()`.
- **`host.share` is usually all it takes**, or `<host-share>`, a button with the same screen behind it. `host.groups.open()` is the screen for groups, and `host.groups.open( id )` the one of a group.
- **Something with many docs that people share**, such as a board, is a group: make one, save each doc with it, and a new member has them all with one change.
- **Docs that are there already** go into a group with `host.docs.putInGroup( "cards" , ids , board.id )`, 500 at most in one call, as if they had been made in it. Only somebody who manages a doc can do that, it cannot be undone, and whoever had the doc in another way has it no more. It can be asked again if it broke off.
- **What each may do** is `read`, `add` (only put items at the end of lists, with `addToList`) or `change`, which includes deleting. What is not allowed fails with `read_only` or `add_only`. Hide such buttons by the `can` of `docs.access`, or by the `can` of the doc itself, which `get`, `list` and `watch` give for a doc that is shared and leave out for one that is not. `host.me.role` is `viewer` for somebody who never changes anything.
- **The host asks the person first** when the app shares with a person or group for the first time, lets somebody manage who has it, or changes a group that the app did not make, and each time that it gives a doc away. A no fails with `not_allowed`, so leave everything as it was.
- **Everybody is asked once**, at their own first change that goes into a group, also if the app made it. The change waits until they have answered, and the question needs a connection. In a test, press `#ask-yes` in `page`, or use `answering`.
- **Somebody who can only read a group** is refused only if a new doc names it. Without `group` they make a doc of their own that nobody else sees, so hide the form from them.
- **Keep the `id` of a group**, not its name. A name works only for a group that an admin or the person themself named, and only if no other such group has it.
- **More of it**: `unshare`, `leave` and `give( "cards" , id , account , { keep: true } )` in `host.docs`, and `list`, `members`, `change`, `leave`, `rename` and `delete` in `host.groups`. A group or doc always keeps somebody who manages it, and `last_manager` says that this would be the last one.
- **A copy of their own** for somebody, which changes apart from the original: `host.copies( "cards" , id )` opens the host's screen with that doc picked, and `host.copies()` opens it with nothing picked. The person sends it there, and whoever gets it has to take it. IDs of docs that went along are changed in the fields that hold exactly such a UUID, so cards still point at their board.
- **A doc that is gone** can be one that is not shared any more. Take `not_found` as that and go back to the list.

### People with no account

```js
const { id , address } = await host.links.make( { collection: "cards" , id: docId , view: "/board" , ends: "2027-01-31T00:00:00Z" } );
const all = await host.links.make( { group: board.id , collections: [ "cards" ] } );   // also what comes later
const box = await host.boxes.make( "parties" , partyId , { most: 200 } );
const send = await host.links.make( { collection: "parties" , id: partyId , box , view: "/rsvp" } );
await host.entries.add( { name , comes: true } );                                 // in the page that such a link opened
const answers = await host.entries.list( "parties" , partyId , box );             // { id , at , by , data }
```

- **A view link** opens the page for reading, and **a send link** only lets somebody put entries into a drop box. The person is asked before each one is made, and the address is given only once. `host.links.list( { collection , id } )` and `host.links.stop( id )` do the rest, and `host.share` has the same on the screen.
- **In such a page** `host.link` is `{ kind: "view" or "send" , ends , … }`, and null in every other. `host.me.role` is `visitor`, and nobody has a name. Hide whatever changes something: it fails with `read_only`. The rest that is not for visitors fails with `not_allowed`.
- **Lambdas** work there only with `lambdas: true`, and one link can start 1,000 calls a day.
- **A doc** can have 100 drop boxes, and one account 1,000 over all docs, so do not make one for each doc in advance. Make it when somebody wants the link.
- **An entry** has 64 KB at most and no files. It is sealed for who can read the doc, so only they see it, in the page and not in a lambda. Treat it as text of a stranger: check it, and never show it as HTML.
- A link for a group leaves out docs made with `others_can` below what the group itself allows.

## Live

```js
const stop = host.docs.watch( "cards" , id , ( doc ) => draw( doc ) );                  // null once it is gone
host.docs.watch( "cards" , { where: { field: "list" , op: "is" , value: "todo" } } , ( { items } ) => drawAll( items ) );
const line = host.channel( { collection: "boards" , id: boardId } );                     // or { group }
line.on( "drag" , ( { card , x , y } , { by , from } ) => moveGhost( from , card , x , y ) );
line.send( "drag" , { card , x , y } );
host.here( { collection: "boards" , id: boardId } , ( people ) => drawFaces( people ) );  // { account , name }
```

- **`watch` in place of `get` or `query`** is all that most pages need: it gives what is there now, and again each time that anybody changed it, on any device. Draw from what it gives, and keep what somebody is typing in a field right now. It gives a function that ends it. Stop it when the view changes.
- **When what a person may do changes**, `watch` gives the doc with its new `can`, and null if it is not shared with them any more. `onChange` is called with an empty list for the first.
- **A query gives 100 docs unless `limit` says more**, up to 500, also in `watch`.
- **A page with neither `watch` nor `onChange`** shows a line that something changed, with a button that loads it again.
- **A channel** is for what is not saved, such as a pointer or who is typing. Of one kind only the newest message waits, so send where something is and not how far it moved. A message has 16 KB at most, can get lost, and is something to show and never a fact. Whoever can only read listens and gets `read_only` for sending.
- **`host.here`** counts this person too, and nobody with a link. `<host-here collection="boards" doc="…">` shows the others without more.

## Without a connection

A page goes on when the host cannot be reached, with no code for it. One that this browser opened before also opens then, at any of its views. `get`, `list`, `query` and `watch` give what this browser knows, and changes wait there and are sent once the host is back. A line of the shell says how many wait.

```js
const stop = host.onOnline( ( { isOnline , waiting } ) => { button.disabled = !isOnline; } );
const { offline , complete } = await host.docs.query( "cards" , {} );            // both are missing with a connection
await host.start( "lambdas/sort-list" , { by: "title" } , { later: true } );     // gives null if it waits
```

- **`host.onOnline`** is told only when it changes, so set the buttons once from `host.isOnline` at the start too.
- **What is there**: all end-to-end docs of a collection that was looked at, and of a host-readable one the docs that this browser has seen. `complete` is false for the second kind, so a list or a sum can lack something.
- **What a change answers** has `waiting: true` if it waits. Treat it as saved. `host.waiting()` lists what waits, and `host.isOnline` says how it is now.
- **If somebody else changed the same field meanwhile**, the person is asked which one stays. `{ clash: "last" }` in the options of a change lets the last one win without a question, which is right for a place in a list, and `"first"` keeps the other one. The question names the field as `fields.<name>` in `language.yaml` does. Numbers and lists count both, so use `addToNumber` and `addToList` for a count or a list, not `set` with a value that the page worked out.
- **A change that makes no sense later**, such as a note that a job is running, has `{ waits: false }` in its options, and then fails with `offline`.
- **What needs the host** fails at once with `offline`: `host.call`, sharing, groups, links, the trash and old copies. An upload waits as long as the page is open.
- **Files** that `host.files.get` gave before are there again, and others give `offline`.
- **A page that opens then has all of its files in one text.** Its styles, scripts, imports, and the pictures and fonts that its HTML and CSS name work as always. A script that loads a file of the page by its address, such as with `fetch( "data.json" )` or `picture.src = "a.png"`, gets nothing. Put such data into a module that is imported, and pictures into the HTML or CSS.
- **`offline: read`** in the settings of a collection lets its docs only be read then, and `offline: "off"` keeps nothing on devices.

## Text that people type

Two people can type in one text, and somebody can leave the page in the middle of a word. The notes of the example do all of this:

```js
field.addEventListener( "input" , () => { host.unsaved( true ); saveSoon(); } );   // about half a second after the last key
host.on( "leave" , save );                                                         // the host waits up to two seconds
const both = host.mergeText( before , typed , theirs );                            // before is what both began with
```

- **`host.unsaved( true )`** as long as something is only in the page, and `false` once it is saved. The browser then asks before the tab is closed.
- **Save with `base_revision`** while `host.isOnline`, and without it otherwise. On `changed`, read the doc, put the two texts together with `mergeText`, show that and save again. It leaves no new word of either side out.
- **If the doc is gone**, keep what was typed on the screen, so that the person can copy it.

## Files

```js
const file = await host.files.put( "videos" , docId , blob , { name , onProgress: ( { sent , size } ) => … } );
const { blob , copy } = await host.files.get( file.id , { size: "small" } );   // or medium, or none for the original
picture.src = URL.createObjectURL( blob );                                       // and revokeObjectURL when it is gone
await host.saveFile( file.id , "Lecture.mp4" );                                  // right after a press
```

A new doc with a file is made first, and the file after it. If the file fails, say so and keep the form, and try only the file again, or delete the doc. `host.files.list( collection , docId )`, `rename( id , name )` and `delete( id )` do the rest. A file belongs to one doc and goes to the trash with it. Deleted by itself it goes there too, and `delete( id , { forGood: true } )` leaves nothing. `host.files.trash( collection )`, `restore( id )` and `purge( id )` are like those of docs. It never changes. `saveFile` takes the ID of a file or a Blob, and a name. If making the Blob took more than a few seconds, the shell asks for one more press by itself. Of pictures the library makes a small copy (512 pixels) and a medium one (2048). An upload that broke off goes on when the person chooses the same file again.

## Undo

The bar has Undo and Redo, and the keys work everywhere. The host keeps what every change did, so a page needs no code for it, and never asks "are you sure" before it deletes something. After an undo the page is loaded again at the same view, with its scroll position and focus.

- **Several changes that are one step for the person** go into one `batch`. If they cannot, use `await host.group( "Move all cards" , async () => { … } )`. The text is what the message says after an undo. Changes of the same field within 2 seconds are one step already.
- **A field that is saved by itself** does so a moment after the typing, on `input`, as the notes of the example do. `change` comes only when the field is left, and not before a reload.
- **Without loading again**: `host.onChange( ( docs ) => { … } )` is told which docs an undo or somebody else changed, as `{ collection , id , deleted }` and for a file also `file`. Read those again and draw them. Use it for a page that takes long to load, or in which someone types for a long time.
- **Buttons of your own**: `host.undo()` and `host.redo()`. They give whether anything was undone.
- **With several people**, everybody takes back their own actions, and never somebody else’s. Where another person changed the same field since, the bar says so and leaves that field alone. Undoing a share takes it back. Taking somebody off cannot be undone. Somebody who can only `add` cannot take back what they added.
- **Something that is only on the screen**, such as a selection, can be a step too: `host.steps.add( { label , undo , redo } )` with two functions.
- **What cannot be undone**: `purge`, and what a lambda did outside the host if it has no [undo lambda](lambdas.md#undo). `await host.canUndo( "docs.purge" )` says so for a verb. Only there a question before it makes sense.

### History

The menu of the bar has History, and `h` or `await host.showHistory()` opens it. The person can look at the app as it was after any action, and go back to that point. A page needs no code for this either:

- **The page is loaded again and reads what was there then**, with the same `get`, `list`, `query` and files. The shell shows a line above it with the time and the way out.
- **It has everybody’s actions** on docs that the person can open now, with a filter by person. Going back takes back only their own, unless they tick everyone’s.
- **Whatever it changes or calls then fails with `in_the_past`**. A page that saves something by itself when it opens has to take that as fine, and show what it has read.

## Lambdas and jobs

```js
const docs = [ { collection: "cards" , where: { field: "list" , op: "is" , value: "todo" } , change: true } ];
const result = await host.call( "lambdas/sort-list" , { by: "title" } , { docs } );

const job = await host.start( "lambdas/find-slides" , {} , { docs: [ { collection: "videos" , ids: [ id ] , change: true } ] } );
for await ( const event of host.follow( job ) ) if ( event.kind === "progress" ) show( event.done , event.text );
const result = await host.result( job );                                         // waits, and throws the job's error

const { items: [ last ] } = await host.jobs( { doc: { collection: "videos" , id } , limit: 1 } );
```

- **`docs` names what the lambda gets**: for each collection `ids`, `where`, or neither for all of it. `change` lets it change them and `create` lets it add others. Without `docs` it can read nothing that is end-to-end encrypted.
- **While a job works on a doc, the page must not write to that doc.** That gives the doc a new key, and the job then gets `no_key`.
- **After a reload**, find the job again with `host.jobs`. Its `state` is `waiting`, `running`, `finished`, `failed` or `cancelled`.
- **A private job cannot go on after a restart of the host.** It fails with `keys_lost`, and its message says to start it again. Show the message and a button.

## Schedules

```js
await host.schedules.save( { name: `card:${id}` , label: "Card due" , lambda: "lambdas/remind" , input: { id } , at: due , collections: { cards: "read" } } );
await host.schedules.save( { name: "report" , lambda: "lambdas/report" , cron: "0 9 * * 1-5" , zone } );
await host.schedules.save( { name: "watch" , lambda: "lambdas/sort" , changes: "cards" } );
const { items } = await host.schedules.list( { prefix: "card:" } );              // each with id, name, input, next_at, paused and job
await host.schedules.delete( items[ 0 ].id );
```

- **Say when in one way**: `at` for one time, `cron` for a repeating one with five fields, or `changes` for the collection whose docs set it off. `zone` is the time zone, and without it that of the person. An `at` such as `2027-03-14T09:00`, without `Z`, is on the clock there, so a change of the clock does not move it.
- **Saving under the same name replaces it**, so save it again whenever its time may be another one. An account can have 1,000.
- **It runs for the person who made it**, as a job, with the collections in `collections`: `read` or `change`. Without them it has those that the lambda lists.
- **It opens no end-to-end docs**, unless the owner lets the host open them. So put what it needs into `input`, which the host can read, or work with docs that the host can read.
- **With `changes`** the lambda gets your `input` with `what` (`made`, `changed`, `deleted` or `entry`), `doc`, `uuid`, `revision` and `undo` added. It runs a few seconds after the last change to a doc. The same change can come twice, so it must stand a repeat. What it changes itself does not set it off again.
- **It pauses** after ten failures in a row, or when the app is closed to its person. `paused` says why, and `host.schedules.resume( id )` lets it go on.
- **Undo** takes back making, changing and deleting one, and never what a run did. If the page keeps it in line with a doc, such as the reminder of a card, say `undo: false` in `save` and in the options of `delete`, and look again after each change of the docs. Otherwise the first undo takes back the reminder and not the card.
- **After a job**, `callback` in the options of `host.start` calls something else: `{ callback: { lambda: "lambdas/tell" } }`, or `{ callback: { webhook: "home" } }` for an address that an admin set up under that name.

## Connected accounts

```js
const all = await host.services.list();       // each with service, name, is_connected, level, wants and missing
await host.services.connect( "google" );      // true if it is connected already
await host.services.disconnect( "google" );
```

These are the services that the lambdas of the page list under [`accounts`](lambdas.md#connected-accounts). If one is not connected, `connect` opens the question of the host in place of the page, and after that the page is loaded again at the same view. So save what is being typed first, call it only when somebody presses a button, and look at `list` when the page starts. The page never gets a token or a key.

## Public sites

A page publishes through [a lambda](lambdas.md#public-sites), and gives it the docs that it needs as in any other call. The first time, the host asks the person and names the address, because everybody can read what goes there. If they say no, the call gives `not_allowed`.

## WebAssembly

With `wasm: true` in its `config.yaml` a page can run WebAssembly, for what is too slow in JavaScript or has to give the same result as a lambda. The `.wasm` lies beside the page and is committed, as the host builds nothing.

```js
const { instance } = await WebAssembly.instantiateStreaming( fetch( "./sums.wasm" ) );
```

To run it [without a connection](#without-a-connection) too, put its bytes into a module, such as `export default "AGFzbQ..."` in Base64, and make it with `WebAssembly.instantiate( Uint8Array.from( atob( text ) , ( letter ) => letter.charCodeAt( 0 ) ) )`.

## Camera, sound and place

The shell does these in a panel of its own over the page, which names the app. List what you use under `browser` in `config.yaml`:

| Function | Listed as | What it gives |
| --- | --- | --- |
| `host.camera.photo( { front , name } )` | `camera` | A `File`, upright and without the place it was taken at |
| `host.camera.video( options )` | `camera`, and `microphone` for its sound | A `File`, 10 minutes at most |
| `host.sound.record( options )` | `microphone` | The same, with sound alone |
| `host.camera.code()` | `camera` | `{ text , kind }` of a QR or bar code, such as `qr_code` or `ean_13`. It fails with `no_reader` if the browser has no reader of its own and could not load the one of the host, so let people type it too |
| `host.place.once( { exact } )` | `location` | `{ latitude , longitude , accuracy , altitude , speed , direction , at }`, with null for what is not known |
| `host.place.follow( work , { exact , ended } )` | `follow_location` | Calls `work` with each new place, or with `{ is_lost: true }`. It gives a function that ends it |
| `host.awake.on()`, `host.awake.off()` | `keep_awake` | The screen stays on while the page is open |
| `host.fullScreen.on()`, `host.fullScreen.off()` | | The page alone, without the bar |

```js
button.addEventListener( "click" , async () => {
	const photo = await host.camera.photo();
	if ( photo ) await host.files.put( "cards" , id , photo );
});
await host.sound.record( { collection: "cards" , doc: id , name: "Note.m4a" , longest: 120 } );
```

- **Only right after a press.** Otherwise it fails with `needs_press`. `keep_awake` needs none.
- **The person is asked once for each app**, and a no fails with `refused`, now and later. My account takes an answer back. Keep a way that works without it.
- **null** means that the person closed the panel.
- **With `collection` and `doc`** a recording goes to the host while it is made, and the answer is that of `host.files.put`. Use it for anything longer than a minute.
- **The file is what the browser makes**: usually MP4, and WebM in some. Read its `type`, and do not count on one.
- **Following** shows in the bar, where a press ends it. It ends with the page, and no browser goes on with it in the background.
- **No live picture or sound inside the page**: browsers give that to no page that is locked in. Use the panel.
- **The host never gets a place** unless the page saves it.

## Notifications

```js
await host.notify( { to: account , title: "Card due" , text: `${title} is due today` , plain: "A card is due today" , link: `/card/${id}` , doc: { collection: "cards" , id } , tag: `card:${id}` } );
```

It goes into the list under the bell, and to the devices and services that the person turned on. Whoever has the app open and in front gets it only in the list.

| Field | What it is |
| --- | --- |
| `to` | `"me"`, an account, `{ group }`, or a list of these. Without it, it is for whoever uses the page |
| `title`, `text` | One of them at least. The name of the app goes in front of the title |
| `plain` | The text for when the person has not allowed that apps name what is in their docs |
| `link` | The view of this app that a tap opens |
| `urgency` | `low`, `normal` or `high`. Only `high` gets through quiet hours, so it is for what cannot wait |
| `doc` | Only who can read this doc is told |
| `until` | A time after which nobody needs it, as `2027-01-31T09:00:00Z` |
| `tag` | A newer one with the same tag takes the place of the older one |

- **The host reads every notification**, also for docs that are end-to-end encrypted. So if `title` or `text` has something of a doc, give `plain` as well, and keep the title general.
- **Whoever cannot open the app or read the doc gets nothing**, and the answer does not say so.
- **60 an hour** from one app to one person go out, and the rest are only in the list. Say several things in one, or use a `tag`.
- **A lambda** sends one with the verb `notices.send`, for example at the end of a long job.
- **It cannot be taken back**, and undo leaves it as it is.

## Claude

Whoever uses an app can connect Claude to it with *Connect Claude* in the menu of the bar. Claude then has tools to read, find, make, change and delete docs, and one for each lambda. Nothing has to be built for that, but Claude sees only the docs and not the page. So write down what the page takes for granted, in a `guide.md` beside `config.yaml`, and add `guide: guide.md` there:

```markdown
`cards` holds the cards of the board. Each doc is one card.

- `title`: a short text, never empty.
- `list`: `todo`, `doing` or `done`. A new card starts in `todo`.
- `due`: a day such as `2027-03-01`, or not there.
- `place`: a number that orders the cards of a list, the smallest first. Give a new card one more than the largest.
```

- Say for each field which values it can have, what a missing one means, and what has to stay true between docs.
- Say what a new doc needs so that the page shows it well.
- Write no secrets into it, and no personal details. It is part of the repo.
- What a lambda takes and gives is in its `description`, `input` and `output`.

If an app has several pages, Claude gets the guides of all of them. It gets none if its person left out some of the collections, because a guide names them.

## Errors

A page that hides the bar needs a button with `host.report()`, which opens the host's form to report a problem. The person sees what is sent with it, and nothing of a doc is in it.

While the owner works on the host, a change can fail with `read_only_now`. In a collection that works offline it waits in the browser and is sent afterwards, so the page has nothing to do.

Every function throws a `host.Error` with `code`, `status`, `source` (`host`, `lambda` or `browser`), `message` and `details`. Decide by `code`, never by `message`. The library has already tried again after what passes, so show it, keep what the person wrote, and offer a button. A change of a doc whose answer got lost is asked for again and made once. For `host.call`, `unreachable` can mean that the lambda ran and only its answer got lost.

## Texts

`language.yaml` has groups of texts. An element with `data-i18n="list.add"` gets its text by itself, and `host.text( "list.counted" , { notes: 3 } )` gives one with `{notes}` filled in. A label for a button that has only an icon is set in the script, with `setAttribute( "aria-label" , host.text( … ) )`.

## Shortcuts

```js
await host.shortcuts.add( { id: "add" , keys: "n" , run: () => add() } );        // the name is shortcuts.add in language.yaml
await host.shortcuts.add( { id: "search" , keys: [ "/" , "Mod+k" ] , run: () => search.focus() } );
```

- **Keys** are written as `n`, `?`, `Escape`, `Alt+ArrowUp` or `Mod+Shift+k`, where `Mod` is Cmd on a Mac and Ctrl elsewhere. While someone types in a field, only those with `Mod` and `Escape` count, and none does while a dialog is open.
- **The host has** `?` for the list of all shortcuts and `Mod+/` for going to the bar and back. Taking one of its keys fails with `shortcut_taken`.
- **Each person can choose other keys** or switch one off, in the list that `?` opens. Show the keys that `host.shortcuts.list()` gives, never the ones written in the page.
- Every main task has one, besides its button.

## Ready-made pieces

Elements from `pieces.js` that work with the keyboard, by touch and with a screen reader, in the person's theme. Use them before writing one. They have no shadow root, so classes and styles of the page reach what is in them, and the few words of their own come from the host. `skill/host-app/example` uses some.

| Element | How it is written | What the script does |
| --- | --- | --- |
| `<host-dialog>` | A heading, which is its name, and what is in it. A button with `data-close="yes"` closes it with that | `await dialog.show()` gives what it was closed with, or nothing for Escape. `close( answer )`, `isOpen` |
| `<host-panel>` | The same, at the side and full width on a phone. It has its own Close | `panel.show( "/card/7" )` gives it an address: closing it goes back, and Back closes it. At the start, and in `host.on( "view" , … )`, the page shows it for the view that is open. That event is only for Back and Forward, and not for what the page does itself with `show`, `close` or `host.go`, so fill the panel before `show`. `show` gives what the panel was closed with, as in a dialog |
| `<host-menu>` | First the button, then a `<div>` with the buttons and links | It sends `open` before it opens, to fill the list then |
| `<host-tabs aria-label="…">` | First a `<div>` with the buttons, then one element for each | `change` with `event.detail`, the number of the tab, and `tabs.at` |
| `<host-list aria-label="…">` | Its children are the items. `group` lets them go to other lists with the same one, `across` is for items beside each other, and with `disabled` nothing can be moved for now, such as during a search. A `<div data-fixed>` stays, such as one with the button to add an item. The menu for moving goes into the element with `data-move`, or at the end of the item. `data-name` is the name of an item that is said | `move`, with `{ item , from , to , before }` in `event.detail`. All four are elements: the child that moved, the two lists, and the item that it goes in front of, or null for the end. So give each child a `data-id` of your own. Save it there. `preventDefault()` leaves the item where it was |
| `<host-field>` | A `<label>`, one input, select, textarea or `<host-date>`, and a `<div data-help>` if wanted. No `for` and no IDs | `field.error = "…"`, and `""` when it is right |
| `<host-date kind="datetime">` | `kind` is `date`, `time` or `datetime` | `value` as in RFC 3339, or null, and the usual `change` |
| `<host-file collection="videos" doc="…" multiple accept="image/*">` | Nothing in it | `done` with what the host knows of the file. `place.send = async ( file , { onProgress , signal } ) => …` does something else with it |
| `<host-people label="Who">` | Nothing in it. `only="people"` leaves out groups | `value` is a list of `{ kind , id , name }`, and `change` says that it is another one. With `picker.find = async ( text ) => …` it looks elsewhere |
| `<host-here collection="cards" doc="…">` | Nothing in it, or `group` in place of the two | The first letters of who else has it open now |
| `<host-share collection="cards" doc="…">` | Nothing in it | A button with the first letters of who has the doc. It opens the host's screen of that by itself |
| `<host-message>` | Empty, once in the page | `message.show( text , { button , run } )`. It goes away after 8 seconds |
| `<host-state>` | What is there as usual, and an element with `data-state="empty"` for when there is nothing | `state` is `"loading"`, `"empty"`, `"error"` or `""`. `fail( error )` shows an error, and Try again sends `retry` |

A menu opens over everything, but not out of an element with `content-visibility: auto`, `transform` or `contain`. Give such an item `:has( [aria-expanded="true"] ) { content-visibility: visible; }`. Put `content-visibility: auto` into `@supports not (font: -apple-system-body)`, which leaves out Safari: there an item stays empty that comes into sight because another one was deleted, and the first press on it is lost.

A page that draws its own dialog uses `<dialog>` with `showModal()`, and follows the rules below itself.

## Look

Text in a button that changes by itself, such as a progress, goes into a `span` in it, and a row in which something changes is changed and not made again. Otherwise Safari drops a press that is under way.

`host.css` is Bootstrap 5.3 with its icons (`<i class="bi bi-trash" aria-hidden="true">`) and the host's look. Use its classes (`btn btn-primary`, `form-control`, `card`, `alert`). Each person chooses a theme, light or dark, and the page gets its colors by itself, so use these variables and no colors of your own unless the app is about them:

| For | Variables |
| --- | --- |
| What is behind everything | `--host-background`, `--host-surface` for cards, `--host-bar` for heads of tables and the like |
| Text on any of those | `--host-text`, `--host-muted`, `--host-link`, `--host-second-ink`, `--host-danger` |
| Areas with text on them | `--host-accent` with `--host-accent-text`, `--host-second` with `--host-second-text`, `--host-danger` with `--host-danger-text` |
| Lines | `--host-border` between things, `--host-edge` around what can be used |
| The rest | `--host-radius`, `--host-shadow` |

`--host-accent` and `--host-second` are never the color of a text or an icon, because they can be too close to what is behind them. What is drawn in a canvas takes the colors from `host.theme.colors`, and draws again in `host.onTheme( work )`.

- **`row` and `col` are classes of Bootstrap**, and so is every other short name of its grid. Call your own something else, or its rules come along.
- **A quiet button** is `btn-outline-secondary`. `btn-outline-primary` can be too pale to read.
- **`overflow: hidden` cuts the focus ring** of what is at the edge. Give such a box some padding, or use `overflow: clip` with `overflow-clip-margin`.
- **From 320 pixels wide**, with nothing that scrolls sideways. Give long words `overflow-wrap: anywhere`, and flex children `min-width: 0`. A `.btn` with a text that people write also needs `white-space: normal`.
- **On a touch screen** what is pressed is at least 44 pixels high and wide, and text in a field at least 16 pixels, or an iPhone zooms in.
- **Text at twice its size** still fits, and zooming is never blocked. A row with a name and a few buttons has no room for that on a small phone, so let it wrap: `flex-wrap: wrap` for the row and `flex: 1 1 8rem` for the name. `<host-list>` adds one more button to each item.
- **Every field has a `<label>`**, every button a text or an `aria-label`, and what appears by itself has `role="status"`, or `role="alert"` for an error. What changed elsewhere on the screen is said with `host.announce( text )`.
- **Works with the keyboard alone**, and what can be dragged can also be moved with a button.
