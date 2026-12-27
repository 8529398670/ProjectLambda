# Tests

`scripts/test.sh` runs everything, and `scripts/test.sh browser --project=chromium notes.spec.js` one file in one browser, which is the quick way while you build. For one test add `-g` and a single word of its name. Run only one at a time: they share the build of the host, and some look at how long something takes. The code has tabs and spaces inside parentheses, and `scripts/format.py <folder>` in the host's repo puts them in.

The browser tests start a host of their own, with an owner who is signed in and the app added. `tests/playwright.config.js` says which: `name` is that of the repo, which has to be the one in the paths of `setup/*.yaml`, `apps` has the files in `setup/`, and `pages` the addresses.

## In the browser

These files are in `ProjectLambda/tests/browser/`, and `tests/notes.js` in the example passes on what is needed.

| From `fixtures.js` | What it does |
| --- | --- |
| `test` with `{ owner }` | A page whose browser is signed in |
| `appFrameOf( page )` | Waits for the app and gives its frame. Buttons of the app are in the frame, and those of dialogs, such as Delete, are in `page` |
| `breakCalls( page , pattern )`, `mendCalls( page )` | Makes the verbs fail that fit the pattern, as if the network was gone. All changes of docs are sent as `^docs\.batch$`, an upload as `^files\.(send\|finish)$`, and lambdas as `^lambdas\.` |
| `refuseCalls( page , pattern )` | The host says no to them, until `mendCalls`. Use it to see what the app does if something is not saved, because a change of a doc that is only lost on the way waits |
| `isKept( page , "/notes" )`, `openAway( page , address )` | The first waits until the browser can open the page by itself. The second cuts the connection, opens a whole address and gives the frame of the app |

| `another( browser , work )` | Runs `work( page )` with a browser that has never been at the host, such as for a link |

| From `share.js` | What it does |
| --- | --- |
| `run( frame , work , ...values )` | Runs a function in the page with these values, and gives its result or the code of its error |
| `answering( page , "yes" , work )` | Says yes or no to the question that the host asks during `work` |

The example's own `together` runs with the owner and a second person who joined by an invite, and its `party` also makes a note and shares it with them. Copy both for an app with several people.

| From `waiting.js` | What it does |
| --- | --- |
| `goAway( page )`, `comeBack( page )`, `isSent( page )` | Cuts the connection of a page that is open, brings it back, and waits until every change was sent |

| From `fits.js` | What it does |
| --- | --- |
| `SIZES` | Five sizes from a small phone to a computer |
| `LONG` | A word that is too long for a small phone. Put it into every text that people write |
| `checkOf( page , info , touch , special )` | Gives a function that takes the name of a screen, saves its picture and checks that nothing is cut off, covered, outside or too small for a finger. On a small phone and a computer it also runs axe-core, in every theme on the computer, looks at text of twice the size, and finds what still moves when the device asks for less. It uses `page.frames()`, so it looks at the app and at the shell around it. `special` has selectors for what follows other rules: `scrolls` for a part that scrolls by itself, `column` for columns that scroll sideways, `menu` for what opens over other things, and `also` for more elements to check |

- **Docs for a test**: `frame.evaluate( async () => { … } )` can use `host` as the page does. All tests of a file can share a host, so begin with none, as `openNotes` does.
- **A doc with a file**: make the Blob in there, such as with a canvas and `convertToBlob`, and use `host.files.put`. Give the picture strong colors, so that you can see in the pictures whether it is shown.
- **Choosing a file**: `frame.locator( "input[type=file]" ).setInputFiles( path )`.
- **After an undo** the page is loaded again, so the frame from before is gone: call `appFrameOf( page )` again. The buttons are `page.locator( "#bar-undo" )` and `#bar-redo`. The message about it has a button with the same name.
- **Moving an item** of a `<host-list>`: `frame.getByRole( "button" , { name: "Move Milk" } )` opens its menu, with “Move up”, “Move down” and the other lists.
- **A download**: `const download = page.waitForEvent( "download" )` before the press, then `await ( await download ).path()`.
- **A job** takes a moment to start. Give the first `expect` after it 45 seconds.
- **The time limit of a test is a minute**, also for a click on something that never comes.
- **After a step to another view**, first wait for something that only that view has. A field can still have the value from before.

## Lambdas

`lambdas.call( name , input , docs , job , time , answers=… , files=… , written=… )` in `tests/lambdas.py` compiles the lambda, runs it once and gives its answer and the requests it made. `answers` has what the pretend host says to other verbs than `docs.list`, by the verb. What needs a real host, such as a change that clashes, belongs into the browser tests.
