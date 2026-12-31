# Build order and later

## The two test apps

The host is built together with two small apps, so every part is tried in a real app as soon as it exists. They stress opposite halves of the plan:

| | TodoBoard | VideoToSlides |
| --- | --- | --- |
| Mostly tries | Docs, people and pages | Running code |
| Parts it leans on | End-to-end docs, sharing, live updates, undo, offline, Claude | Firecracker, image builds, long jobs, large files, memory limits |
| The question it answers | Is an app fast and pleasant when the host cannot read its docs? | Can a sandbox do heavy work without slowing the live apps? |

- **New and small**: both are written from scratch for the host and grow a little in each step. They are not conversions, and need not match the existing apps of the same name.
- **The existing apps are not touched.** They stay up with their own data, and nothing is moved until step 8.
- **Fixes are for every app.** When one of the two shows a problem, the plan changes in a way that any app can use, never with a rule for that one app.

## How each step goes

1. **Build** the host parts of the step, and the pieces of the two apps that use them.
2. **Use** both apps the way they are meant to be used, at the sizes of a phone and a computer. Claude does this, with the browser tests, the pictures they leave and the iPhone simulator. The owner is never asked to try each device.
3. **Write down** everything that was wrong, slow or annoying, in the host and in writing the app.
4. **Fix the plan first**, then the host and the apps. A finding that changes an earlier step is fixed there, not worked around.
5. **Go round again** until the step’s “Done when” holds and a round finds nothing that changes the plan. Only then does the next step start.

- [Findings](#findings) are kept in a list at the end of this file, each with what changed in the plan.
- Until step 4 is done, the host holds only test data, which can be thrown away after any change. From then on it holds real data, and the rules in [Data without versions](09-data.md#data-without-versions) apply.
- The two apps are simply changed along with the host. Nothing is kept only so that an older version of them still works.

## Code style

These are the owner’s preferences, for all code in this repo.

- **Spaces inside brackets and around commas**, as in the owner’s Go and Python templates: `f( a , b )`, `rows[ 0 ]`, `{ "a": 1 }`. An empty pair stays closed: `f()`, `[]`, `{}`. So do brackets that close together at the start of a line: `});`. This one is a setting, `closing_brackets` in `.editorconfig`: `together` is the default, and `spaced` gives `} );`.
- **At the end of a line**, the comma has a space before it in Rust and Python, and none in JavaScript.
- **In Python**, a keyword argument or default keeps a tight `=`: `f( a , key=1 )`.
- **An indent is a tab, shown 5 wide**, in Rust, Python, JavaScript, CSS, HTML and shell scripts. YAML allows no tabs and keeps 2 spaces.
- **CSS and HTML** have only the indent from this list. Inside `var(--name)` and the like there are no spaces.
- **`scripts/format.py`** formats the Rust, Python and JavaScript. It also makes tabs of indents written with spaces, in CSS and HTML too, and reports one that is not a whole number of tabs. `scripts/test.sh` runs it with `--check`.
- **Never run `cargo fmt` by itself**, or let an editor format Rust on saving: rustfmt has no setting for this spacing and takes it out. `scripts/format.py` puts it back.
- **Left as they are**: files in a `vendor/` folder, and what is inside strings.

How pages look has its own list, in [Rules for pages](04-ui-pages.md#rules-for-pages).

## Two rules that keep things apart

Most of what the reviews of step 6 found in the browser, and the worst that they found last in the host, came from two causes. These rules close them for good, so a problem of this kind is solved by keeping to them and not by one more special case.

- **Another link is a fresh page.** When a link is opened in a tab that already shows one, the shell loads the page anew. So nothing in memory is left of the person or the link before. The one exception is the same invite again while the host has not answered, because what was sent then goes again. An invite or a link to get back in that is pasted into a field is opened in the same way.
- **The host never saves an old copy.** Whatever changes a record reads it in the same transaction. `change` in `src/store.rs` does both. While the host’s own tests run, `put` ends them if a record is there that this transaction has not read. Where the old one does not matter, or only one place in the host ever writes it, the code says so with `replace`. What was decided from an earlier look, such as whether something is over, is asked again in that transaction.

## Models and effort

Each step is planned, built and reviewed by Claude Code, with these settings:

| Part of a step | Model | Effort | Session |
| --- | --- | --- | --- |
| Plan it | Opus 5.6 | High | A new one for each step |
| Build it | Opus 5.6 | Medium, or high for the parts below | A new one, which starts from the step’s plan |
| Repeat a pattern that already has a finished example, run tests, fix simple failures | Sonnet subagents | Their default | Inside the build session |
| Review it | Opus 5.6 | High | A new one, so it does not lean on the builder’s reasoning |
| Fix the plan after a round | Opus 5.6 | High | The review session |

These parts are built on high, because a mistake there is hard to see and expensive to undo:

| Step | Built on high | The rest, on medium |
| --- | --- | --- |
| 1 | The calling contract with its keys and lambda calls, the envelope, sealing, and the shell’s locked frame | Setup, sign-in screens, collections, the container, TodoBoard |
| 2 | All of the host’s part: keys, signatures, the sealed connection, keyed calls, signing in at an app’s own address | TodoBoard’s pages and search |
| 3 | Firecracker and how the host uses it, image builds, the network proxy, files, jobs and streams | Repos, releases, the other calls, screens, the skill, both apps |
| 4 | Backup and restore, updates of the host, actions and undo, how a packed app runs its lambdas | Themes, ready-made pieces, history, trash, alerts, exports, ProjectPortal, both apps |
| 5 | Access rights, group keys, recovery and escrow, offline clashes | Screens, invites, live updates, both apps |
| 6 | What a key or connector may open, webhooks that add to end-to-end collections, client keys, lambdas that reach any site, what can be published and the site server’s walls | Schedules, notifications, connected accounts, both apps |
| 7 | Changing many people at once, moving, merging and linking instances, mirrors, the WebAssembly runner, collections that only lambdas write, private datasets, public endpoints, the helper and its encrypted packages | Everything else |
| 8 | Checking that all of an app’s data arrived, and deleting the old copy | The moves themselves |

- **One step at a time.** The detailed plan of a step is written only when the one before it is done, because its findings change what comes next.
- **The step’s plan** is a file in `PLAN/steps/`, such as `PLAN/steps/1.md`. It lists the pieces in the order they are built, the files each one touches, how each is tested, and which effort it needs. The build session keeps it up to date with what is finished, so a new session can carry on from it.
- **The review** checks the code against the step’s “Done when” and the parts of the plan it links to, and tries both apps itself. For steps 2, 3, 5, 6 and 7 it also tries to break in: to read a doc without its key, to leave the sandbox, to reach another account’s data, and to get from a public address to anything that is not public.
- **When medium is not enough**: if the same problem survives two attempts, that piece goes to high.

## Build order

### 1. Smallest working host

The detailed plan is in [steps/1.md](steps/1.md).

- **Host**: the [setup](23-operations.md#setting-up-the-host) of one owner and one instance, [sign-in links](06-sign-in.md#sign-in-links) with the Sign in button, [the shell](04-ui-pages.md#the-shell) with its locked frame, the [calling contract](05-contract.md#calling-contract), collections and docs, and lambdas on the local process runner. Docs are host-readable for now, and pages and lambdas come from a folder on the machine.
- **TodoBoard**: one board with cards to add, edit, move and tick off. One lambda, such as sorting a list.
- **Done when**: the owner opens the app through the tunnel, moves a card, the layout tests pass at the sizes of phones, and the lambda reads and changes the same docs.

The wire format, the envelope and the algorithm ID byte are in place from here on, so later steps add to them.

### 2. Private docs

The detailed plan is in [steps/2.md](steps/2.md).

- **Host**: [end-to-end docs](10-encryption.md#data-keys-and-e2ee) as the default, the [owner key](10-encryption.md#the-owner-key) with a passkey and a printed recovery key, sign-in links that open docs, the [sealed connection](10-encryption.md#the-sealed-connection), [keyed calls](10-encryption.md#doc-keys-in-lambda-calls), and [an address of its own](03-routes-and-addresses.md#an-apps-own-address) for an app that wants one. Also [queries](09-data.md#collections-and-queries) and indexes, because the host and the browser have to answer them alike, the rest of the [doc verbs](09-data.md#data-without-versions) that change a small part, and the screen that lists sessions and devices.
- **TodoBoard**: the same board, now end-to-end, with search in the browser.
- **Done when**: a copy of the host’s disk and its `secret.key` shows no card text, a second device opens everything from one link, the recovery key alone gets everything back, the board also opens at an address of its own with no second sign-in, and a board of 500 cards feels no slower than the existing TodoBoard in the same browser.

### 3. Real code in sandboxes

The detailed plan is in [steps/3.md](steps/3.md).

- **Host**: [repos](02-functions-and-repos.md#repos-and-layout), [safe releases](19-runtimes-and-updates.md#safe-releases) with rollback and the test instance, [Firecracker](18-sandbox.md#firecracker-in-docker), [image builds](18-sandbox.md#building-images), the network proxy, limits, [files](09-data.md#files) and [long jobs](17-calls-and-jobs.md#long-jobs). Also the rest of the [calls](17-calls-and-jobs.md#calls): warm lambdas, several calls at once, lambdas that call lambdas, locks, streams, logs, [slow lambdas](23-operations.md#slow-lambdas), and [retry keys](05-contract.md#on-every-call), with [limits and secrets](07-people-and-permissions.md#limits-and-secrets). Then the screens for apps, collections, repos and logs, dialogs and [saving a file](04-ui-pages.md#what-the-shell-does-for-a-page) through the shell, [the skill](22-building-apps.md#the-skill) and [the check command](22-building-apps.md#the-check-command), so the apps are written the way later ones will be.
- **VideoToSlides**: upload a video, watch the progress, and get the slides back as pictures. Its lambda is Python with ffmpeg, built from a Dockerfile. It runs once with a host-readable video and once with an end-to-end one, as a keyed job.
- **TodoBoard**: moves to a repo and onto Firecracker, with no change to its code.
- **Done when**: a one-hour lecture becomes slides while the live apps on the machine stay healthy, a job survives a restart of the host if it is not keyed, a keyed one fails with a clear message, and a broken push leaves the last good version running.

### 4. Safe for real data

The detailed plan is in [steps/4.md](steps/4.md).

- **Host**: [backups](15-backups-and-exports.md#backups-and-recovery) with the restore test, [app export and import](15-backups-and-exports.md#app-export-and-import), [packing an app to run by itself](15-backups-and-exports.md#running-an-app-without-the-host), with or without ProjectPortal, [old copies and trash](09-data.md#how-long-things-are-kept), [throwaway data](09-data.md#throwaway-data), the activity log, [undo and history](12-undo-and-history.md#undo-and-redo), [themes and shortcuts](04-ui-pages.md#look-text-and-shortcuts), the [ready-made pieces](04-ui-pages.md#ready-made-pieces) with [accessibility](04-ui-pages.md#accessibility) on every screen there is so far, [alerts](23-operations.md#alerts), [updates of the host](19-runtimes-and-updates.md#updating-the-host) and [getting the owner back in](08-everyday-management.md#getting-the-owner-back-in).
- **Both apps**: undo, history and trash work without code of their own. VideoToSlides adds picking, cropping and exporting to PDF and PowerPoint. Both change over to the ready-made pieces.
- **Done when**: a host that loses its power at any moment starts with all it had saved, a failed host update puts the old version back by itself, both apps run packed on another machine with their exported data while the main host is off, one packed with `--portal` shows up in ProjectPortal, both apps can be used with the keyboard alone and the checker finds nothing in any theme, and the owner starts to keep real boards here.

### 5. Other people, and many accounts

The detailed plan is in [steps/5.md](steps/5.md).

- **Host**: [the owner’s own accounts](07-people-and-permissions.md#the-owners-own-accounts), several instances, roles, invites, groups and [access modes](11-access-and-sharing.md#access-modes), [2FA and passwords](06-sign-in.md#sign-in-and-session-keys), [live updates](05-contract.md#live-updates-and-channels), [offline](13-offline.md#working-offline), and the [overall pick](10-encryption.md#the-overall-pick) with its Security screen, [owner recovery](10-encryption.md#owner-recovery) and [host escrow](10-encryption.md#host-escrow).
- **TodoBoard**: a shared board that two people change at once, a view link, and changes made with no connection.
- **VideoToSlides**: slides shared with a group.
- **Done when**: two people in two browsers see each other’s changes live, an offline change arrives without losing anyone’s work, a person who lost every device gets back in with one restore link, and both apps work on all three overall picks or say plainly what they cannot do.

### 6. Claude, and work while nobody is there

The detailed plan is in [steps/6.md](steps/6.md).

- **Host**: [Claude connectors](21-outside-services.md#claude-connectors) and [the one for everything](21-outside-services.md#one-connector-for-everything), [API keys](05-contract.md#api-keys-and-scripts), [clients outside the host](05-contract.md#clients-outside-the-host), lambdas that may reach [any public site](18-sandbox.md#any-public-site), [schedules and triggers](17-calls-and-jobs.md#schedules-and-triggers), [notifications](21-outside-services.md#notifications) with the [home screen icon](06-sign-in.md#on-the-home-screen) an iPhone needs for them, [incoming webhooks](21-outside-services.md#incoming-webhooks), [connected accounts](21-outside-services.md#connected-accounts) and [public sites](21-outside-services.md#public-sites).
- **TodoBoard**: Claude reads and adds cards in the collections it was given, a reminder arrives on the day a card is due, a webhook adds a card to an end-to-end board, and a small browser extension adds the page being read as a card.
- **VideoToSlides**: takes a video from any link, with a small lambda that only fetches, tells the person when it is done, exports to Google Slides, and publishes a set of slides as a public site.
- **Done when**: all of that works with every page closed, a collection that was not ticked stays shut to Claude, the extension reaches nothing but its one app, the lambda that fetches reaches no doc, no secret and nothing on the home network, and someone with no account can open the published slides while the host itself is stopped.

### 7. Everything else

The detailed plan is in [steps/7.md](steps/7.md).

- **Host**: [always-on lambdas](17-calls-and-jobs.md#always-on-lambdas), [collections that only lambdas write](09-data.md#collections-that-only-lambdas-write), [public endpoints](21-outside-services.md#public-endpoints), which need those, live messages on their docs, [datasets](09-data.md#datasets), the [helper](20-on-your-computer.md#the-helper) for a person’s own computer with the [WebAssembly runner](18-sandbox.md#the-webassembly-runner) it needs, [copies, moves and mirrors](14-copies-and-mirrors.md), managing people with [the owner’s view of everyone](08-everyday-management.md#the-owners-view-of-everyone), [merging](14-copies-and-mirrors.md#merging) and [linked instances](07-people-and-permissions.md#linked-instances), the rest of [what the shell does for a page](04-ui-pages.md#what-the-shell-does-for-a-page), and the rest of [everyday management](08-everyday-management.md).
- **Three more small apps**, because the first two need none of the first three parts: one that watches for something all the time, like FlyoverNotifier, and follows the person on a map, a card game with hidden hands, like Rook, where players see each other’s cards move, and a blog with comments and a search over all its posts from a dataset.
- **TodoBoard**: people of two linked instances share a board.
- **Done when**: every part of this plan has been used by at least one app, two linked instances work as one in TodoBoard, two accounts are merged and taken apart again and every doc opens each time, a new menu on a blog of 10,000 posts is one changed file, a lambda with 512 MB answers from a dataset of 4 GB while a new one is built, a dragged card shows on the other screens with no lambda call, and a crawler running flat out on the public endpoints does not make the other apps noticeably slower.

### 8. Moving the existing apps

One app at a time with the temporary tools, starting with the smallest. Each old app stays up until its replacement is checked, and the tools are removed after the last move.

#### Room on the disk

Measured on the first machine on Dec 24, 2026:

| What | Size |
| --- | --- |
| Data of all live apps | 58 GB |
| The largest app | 40 GB, of which 12 GB is a cache that does not move |
| The next two | 10 GB, and 4 GB that becomes a [dataset](09-data.md#datasets) |
| All others together | About 4 GB |
| **Left to move** | **46 GB** |
| Free on the disk | 114 GB of 457 GB |
| Docker’s build cache | 70 GB, of which 68 GB can go |

- **The ceiling goes from 20 to 100 GB** when this step starts, with 12 GB of it for images. That holds the 46 GB, the images, about 15 GB of old copies, trash, logs and datasets that are being built, and the [15%](09-data.md#when-the-disk-fills-up) that stays free.
- **Docker’s build cache is cut to 20 GB first**, and kept there. It gives back about 50 GB. The next build of each app takes longer once.
- **Before each move**, the tool measures the app again, leaves out its caches, and says how much it needs and how much there is. It does not start unless the data and a fifth more fit, under the ceiling and on the real disk, with the 15% still free.
- **One move at a time**, so only one app is there twice. When its replacement is checked, the old app is stopped, and its data stays for 14 days. Then the owner is asked, and it is deleted only after a yes and with a tested backup of the new one.
- **Limits for people**: the default of 2 GB each is too small for some. The tool lists who would go past their limit, and the owner sets theirs before the move.
- **No extra copies**: an import makes one copy of each doc and no old ones.
- **Backups**: each file goes to Google Drive once, so the first nights after a move send all of it. The tool checks beforehand that Drive has room.

## Later

- WebAssembly for many functions on the host is a goal, but later. The runner is there from step 7, and new lambdas are [in Rust by default](22-building-apps.md#which-language) so that they can move to it.

## Findings

| When | What was found | What changed |
| --- | --- | --- |
| Planning step 1 | Keys, retry keys and `Retry-After` were HTTP headers, but the sealed connection, vsock and WebAssembly carry no headers | They are fields in the JSON, and the status is in the envelope too ([Calling contract](05-contract.md#calling-contract)) |
| Planning step 1 | A lambda had no way to give an error of its own, and an odd result could look like one | Stdout holds `result` or `error` ([Calls](17-calls-and-jobs.md#calls)) |
| Planning step 1 | Lambdas reached the host differently on each runner, so their code could not stay the same | Always plain HTTP on 127.0.0.1 ([Calls](17-calls-and-jobs.md#calls)) |
| Planning step 1 | The default base image was never described | Alpine with Python 3 ([Runtimes and dependencies](19-runtimes-and-updates.md#runtimes-and-dependencies)) |
| Planning step 1 | The template’s headers would block a locked page’s own scripts | Page files are marked `cross-origin` ([The shell](04-ui-pages.md#the-shell)) |
| Planning step 1 | Several parts were in no step, such as queries, retry keys, locks, logs, themes, 2FA and the home screen icon | Each has a step now ([Build order](#build-order)) |
| Building step 1 | The owner wants the host in Rust and not in Go | Pieces 1 to 4 were written again in Rust before anything ran on the EliteDesk. The example calls, the known answers and the screens stayed as they were ([Step 1](steps/1.md#progress)) |
| Planning step 1 | Every push builds an image on the EliteDesk, where Docker’s build cache already takes 123 GB | The build keeps its cache apart, and its growth is checked ([On the EliteDesk](steps/1.md#how-it-stays-out-of-the-way)) |
| Building step 1 | Cloudflare’s bot detection puts a script of its own into every HTML page | Every answer says `no-transform`, and the HTML then arrives unchanged ([Reaching the host](03-routes-and-addresses.md#reaching-the-host)) |
| Building step 1 | A page could move to a view whose address belongs to another page of its app, and a reload would then open that one | Opening a page also gives the paths of all pages of the app, and such a view is refused ([Views](steps/1.md#views)) |
| Building step 1 | The owner wants every app to be able to run without the host | An app can be packed with a small copy of the host, in step 4 ([Running an app without the host](15-backups-and-exports.md#running-an-app-without-the-host)) |
| Using step 1 | `set` made a missing doc, so a change to a card that was never saved left half a card | `set` and `replace` make one only when asked ([Doc verbs](09-data.md#data-without-versions)) |
| Using step 1 | A page could not undo the step that opened a panel, so Back did nothing once | `page.go` has `back` ([Views](steps/1.md#views)) |
| Using step 1 | A locked page can reach other sites through WebRTC in Chrome and Safari, and no policy stops it | It is written down as a gap, and importing a page points it out ([Threat model](16-threat-model.md)) |
| Using step 1 | On a touch screen, the field for a sign-in link was small enough that an iPhone zooms in on it. The browser tests looked at no layout | Every screen is checked at five sizes in three browsers, so no step waits for the owner to try a device ([How each step goes](#how-each-step-goes)) |
| Planning step 2 | The browser cannot keep an X-Wing key that no script can copy, and Safari’s signatures differ each time | The key is sealed by one that cannot be copied, and signatures are only ever checked by verifying ([Sealed and signed bytes](steps/2.md#sealed-and-signed-bytes)) |
| Planning step 2 | libsodium’s X-Wing in the host would need C code and `unsafe`, and is as new as the Rust crate | The host uses the `x-wing` crate. The browser keeps libsodium, so each side checks the other ([Key libraries](10-encryption.md#key-libraries)) |
| Planning step 2 | The owner key had no way to sign, and the host could have sealed keys of its own making to a public key | One owner secret gives a signing key and a sealing key ([Keys](steps/2.md#keys)) |
| Planning step 2 | A lasting right for a lambda would let a dishonest host write in its name at any time | A page’s call carries a permit for that call only ([Lambda write rights](11-access-and-sharing.md#lambda-write-rights)) |
| Planning step 2 | A lambda does not need the keys of docs, because the host opens them for its verbs | It gets contents only, and its code is the same for both modes ([Keyed calls](steps/2.md#keyed-calls)) |
| Planning step 2 | A passkey’s own secret can give a signing key | A passkey and the recovery key both sign in by themselves, and the host needs no WebAuthn code until step 5 ([Getting in](steps/2.md#getting-in)) |
| Planning step 2 | The owner wants an app to be able to have its own address, on any domain, and browsers share no sign-in between addresses | The main address signs the person in there by itself, or a link does it for that app alone. It is built in step 2, because sessions, connections and keys are made there ([At an app’s own address](06-sign-in.md#at-an-apps-own-address)) |
| Planning step 2 | The host and a browser sort text and add up numbers in different ways | The order, folding and arithmetic are written down, and both run the same cases ([Rules for both sides](steps/2.md#rules-for-both-sides)) |
| Reviewing step 2 | A few small requests could fill the host’s memory, because JSON takes far more room than its text | Values are counted, all requests share one budget, and someone who is not signed in can send 32 KB ([Size limits](09-data.md#size-limits)) |
| Reviewing step 2 | An index was counted by its text, and lists of numbers take about 25 times as much memory | It counts for what it takes, and one that is too large stays on the disk ([Step 2](steps/2.md#progress)) |
| Reviewing step 2 | One query could take more memory than the host has, or hold up all saves | Queries are limited in length, in time and in how many run at once ([Rules for both sides](steps/2.md#rules-for-both-sides)) |
| Reviewing step 2 | One batch of changes to a large doc, or one page of large docs, could hold up all saves for a minute, and a lambda’s result could take all memory | These calls stop after 3 seconds, no lock is held while a page is opened, and results count toward the memory for answers ([Changes](steps/2.md#rules-for-both-sides)) |
| Reviewing step 2 | One page that asked for too much could keep every other browser waiting, and the sign-in too | The pages take turns, and each browser gets a part of the threads ([Step 2](steps/2.md#progress)) |
| Reviewing step 2 | A device could still act in the moment it was removed, and a lambda after its call had ended | The right to write is asked again inside the write ([Step 2](steps/2.md#progress)) |
| Reviewing step 2 | A permit stayed good for a doc that a device had changed since | It names the revision and the key of each doc, and every change by a device makes a new doc key ([Keyed calls](steps/2.md#keyed-calls)) |
| Reviewing step 2 | The shell believed the host about where a link leads, who was removed and which account key is newest | It works these out from what the owner’s devices signed ([Step 2](steps/2.md#progress)) |
| Planning step 3 | Firecracker’s support for the 6.1 guest kernel, which our test used, ended in September 2026 | The VMs use its 6.18 kernel ([The virtual machine](steps/3.md#the-virtual-machine)) |
| Planning step 3 | A scratch disk would have put a private video on the machine’s disk in the clear | Every scratch disk is encrypted with a key that only its VM has ([Sandbox and network](18-sandbox.md#sandbox-and-network)) |
| Planning step 3 | Every write by a device makes a new doc key, so the keys of all files of a doc would have to be wrapped again each time | The keys for a doc’s files are one short list, and only that is sealed again ([Files](09-data.md#files)) |
| Planning step 3 | A `main` had to be in the repo, but a `Dockerfile` that compiles a lambda makes it | With a `Dockerfile`, `main` can come out of the build ([Repos and layout](02-functions-and-repos.md#repos-and-layout)) |
| Planning step 3 | The plan of step 2 left a question about other accounts to step 3, which has none | It is settled in step 5, where other accounts begin ([Step 2](steps/2.md#progress)) |
| Planning step 3 | A permit names one lambda, but that one can now call others with the docs it was given | The changes of the whole chain are signed with the key of the lambda in the permit ([What a lambda can do now](steps/3.md#what-a-lambda-can-do-now)) |
| Planning step 3 | The host and the runner do not need to share the folder with the disks | They share two sockets only ([Around the VM](18-sandbox.md#around-the-vm)) |
| Planning step 3 | The real apps get a repo of their own, `ProjectLambdaApps` | TodoBoard moves there, and `test-apps/` goes away ([Step 3](steps/3.md#8-todoboard-in-its-own-repo)) |
| Planning step 3 | The nightly backup of the EliteDesk copies everything that a container mounts, so also the disks of the sandboxes | It leaves out what can be made again ([On the EliteDesk](steps/3.md#on-the-elitedesk)) |
| Reviewing step 3 | A doc had one key for all its files, so whoever could open the doc once could open every later file | The key for new files changes with the doc’s own key, and the list of older ones is signed ([Keys](steps/3.md#keys)) |
| Reviewing step 3 | A repo could take a name in another repo, and its lambda was then called in place of the real one | An alias is always in its own repo, and a folder always has the name of its path ([Routes and names](03-routes-and-addresses.md#routes-and-names)) |
| Reviewing step 3 | A small repo could use up the host’s memory, and a slow server or a busy repo could hold up the releases of all others | Everything that Git gives has a limit, repos are fetched beside one another, and news of one repo stop only its own sets ([Step 3](steps/3.md#progress)) |
| Planning a blog as an app | Nothing could be opened by someone with no account and no link | An app can have [public sites](21-outside-services.md#public-sites) of frozen files, and [public endpoints](21-outside-services.md#public-endpoints) for the little that has to be live |
| Checking the plan against the existing apps | A lambda could reach only sites named ahead of time, but step 6 takes a video from any link | A lambda with no docs or secrets can be allowed [any public site](18-sandbox.md#any-public-site) |
| Checking the plan against the existing apps | There was no place for large data that many sandboxes share, such as 4 GB of road maps | [Datasets](09-data.md#datasets), which are read-only disks |
| Checking the plan against the existing apps | Browser extensions and add-ins had no way in, because the host answers no other site | An app lists its [clients outside the host](05-contract.md#clients-outside-the-host), and a person connects one with a button |
| Checking the plan against the existing apps | In a game that only lambdas write, every small live update would have been a lambda call | The lambda says who may send on the doc’s [channel](05-contract.md#live-updates-and-channels) |
| Checking the plan against the existing apps | A page could get the location once, but not follow it or keep the screen on | The shell [does both](04-ui-pages.md#what-the-shell-does-for-a-page) |
| Checking the plan against the existing apps | Nothing was said about screen readers, contrast or use by keyboard, and each app would have drawn its own dialogs and lists | [Accessibility](04-ui-pages.md#accessibility) rules with tests, and [ready-made pieces](04-ui-pages.md#ready-made-pieces) |
| Checking the plan against the existing apps | The existing apps hold 58 GB, and the host may use 20 | The ceiling goes up in step 8, with a check before each move ([Room on the disk](#room-on-the-disk)) |
| Planning step 4 | The machine’s backup job would pause the host, send all files each night and take `secret.key` to Drive | The host decides what to send, a small script delivers it, and that job skips the host ([Sending them](15-backups-and-exports.md#sending-them)) |
| Planning step 4 | Step 3 left the copies of the repos out of backups, although a repo can disappear from its Git host | Their history goes along, and only what can be built again stays out ([What goes where](steps/4.md#what-goes-where)) |
| Planning step 4 | Deleting for good would leave a device that was away unable to tell a deleted doc from a hidden one | A delete seals an empty body, and that small signed record stays ([Deleting](steps/4.md#deleting)) |
| Planning step 4 | The host cannot read which files an old copy of an end-to-end doc names, so it cannot keep them for it | A file that is deleted by itself stays as long as the trash or the actions do ([How long things are kept](09-data.md#how-long-things-are-kept)) |
| Planning step 4 | Calls that share an action ID would let one permit serve several calls | Each call keeps its own ID, and `part_of` says to which action it belongs ([On every call](05-contract.md#on-every-call)) |
| Planning step 4 | Without live updates, a page would go on showing what was undone | The shell loads it again in the same view, unless it asks to hear about changes ([Undoing](steps/4.md#undoing)) |
| Planning step 4 | A restored host would know the owner’s older keys, and a removed device would be back | The newest owner list and account keys are sent within minutes, and a restore takes those ([The list of access](steps/4.md#the-list-of-access)) |
| Planning step 4 | On another host nobody could have opened the end-to-end docs of an export | A sealed export brings the owner’s sealed keys along, and a new host takes its owner from it with the recovery key ([Importing](steps/4.md#importing)) |
| Planning step 4 | The host’s container has no Docker, so it cannot write an image | A script on the machine packs an app, and the portal’s code is compiled only then ([Packing an app](steps/4.md#packing-an-app)) |
| Planning step 4 | A lambda without a virtual machine needs five container permissions and not two | They are named, and the packed host itself has none of them ([Its lambdas](steps/4.md#its-lambdas)) |
| Planning step 4 | The script that updates the host deleted the old images and could not go back | It keeps the old containers until the new version has passed its check ([Updates of the host](steps/4.md#updates-of-the-host)) |
| Planning step 4 | Throwaway data, the activity log and making a database smaller were in no step | All three are in step 4 ([Scope](steps/4.md#in-step-4)) |
| Reviewing step 4 | Once the disk had been full, the database refused everything until the host was started again | The host opens the file again after such an error |
| Reviewing step 4 | While a database was made smaller, an error at the wrong moment could leave the host writing to a file that had no name any more | It changes over to the new file before anything else can fail |
| Reviewing step 4 | A setting that was just saved could be lost in a power cut, because only the file reached the disk and not its folder | The folder is written out too |
| Reviewing step 4 | Shared memory and message queues of a lambda without a virtual machine stayed after its call. The wall refuses to open a queue with a name, but the kernel has made it by then | The guard removes them ([Its lambdas](steps/4.md#its-lambdas)) |
| Reviewing step 4 | Plain buttons showed no focus, the ring on the cards of the board was cut off, and Tab led out of an open dialog | All of them show the same ring, a dialog keeps the focus, and `fits.js` looks at both on every screen |
| Reviewing step 4 | The history had several rows with the same name and minute, so an edit could not be told from a delete | Where the page gave no label, a word says what was done: added, changed, deleted or brought back |
| Reviewing step 4 | The offer to redo stayed on the screen after the next change, over buttons on a phone | It goes with the next change |
| Reviewing step 4 | A dishonest host can leave out a change of an action together with its count, so that an undo takes back only a part | A known limit. Each doc by itself still cannot be forged, and nothing is lost |
| Reviewing step 4 | An app made with only the skill had undo at once, but its author had to guess what a moved item looks like, when a page hears of its view, and how to test an undo | The skill says all of it, and that a row with a name and buttons has to wrap |
| Reviewing step 4 | In Safari’s engine, one export of slides did not start on the first try, once in about 70 runs. The page offered to try again, and nothing was lost. The reason was not kept, and it did not happen again | Open. The page now logs the code of such an error |
| Planning step 5 | From now on the live host has real boards, and a record of a newer version could be read wrongly by the one before | Only new fields and new texts, what reads a format is pushed before what writes it, and every test opens folders of earlier versions ([Real data](steps/5.md#real-data)) |
| Planning step 5 | An update made a copy of the data first only if keys for backups were saved | It always makes one, sealed with a key that the machine has ([Real data](steps/5.md#real-data)) |
| Planning step 5 | The plan had each device sign docs, but since step 2 the account signs, and a removed device gives it new keys | The same for everyone ([Signed device and access lists](11-access-and-sharing.md#signed-device-and-access-lists)) |
| Planning step 5 | Two people who share for the first time had to trust the host for each other’s keys, or compare a code | An invite carries a key that the host never sees, and whoever invited vouches for the new person by it ([Whose key it is](steps/5.md#whose-key-it-is)) |
| Planning step 5 | Sharing one doc and sharing through a group would have been two mechanisms | One signed list for both ([Lists](steps/5.md#lists-groups-and-sharing)) |
| Planning step 5 | The host could seal a group key of its own making to a member | The signed list has a check of the right one ([The signed text](steps/5.md#the-signed-text)) |
| Planning step 5 | From the numbers of changes, another account could tell how much is written in a collection | Positions are sealed by the host ([Which docs a browser gets](steps/5.md#which-docs-a-browser-gets)) |
| Planning step 5 | Keeping live events for 24 hours is not needed, because every doc has the number of its last change | The setting is gone, and a device can come back after any time ([Coming back](13-offline.md#coming-back)) |
| Planning step 5 | A page saved for offline cannot run under the shell’s own policy, and a locked frame cannot use the service worker | It opens in a small page that only the service worker serves. Tried in the engines of Chrome and Safari ([Opening with no connection](steps/5.md#opening-with-no-connection)) |
| Planning step 5 | With an account’s whole key, host escrow would let the host sign as a person, and open docs with an exempt person in them | It gets only keys that open collections ([Host access `all`](steps/5.md#host-access-all)) |
| Before piece 4 of step 5 | Nothing could be merged, and two instances could not work together. The owner wants both, in step 7 | [Merging](14-copies-and-mirrors.md#merging) and [linked instances](07-people-and-permissions.md#linked-instances). Both use the accounts and lists of step 5 as they are |
| Before piece 4 of step 5 | The plan said that a move to another instance leaves the wraps of doc keys as they are, but each is bound to the UUID of its collection | A browser wraps them again, and the contents stay ([Moves and merges](14-copies-and-mirrors.md#end-to-end-docs-in-a-move-or-a-merge)) |
| Piece 5 of step 5 | A password or a passkey without secrets signs in, but shows a new browser nothing about which host it talks to | The browser notes that the host is not proved, and checks it as soon as docs open ([Signing in more safely](steps/5.md#signing-in-more-safely)) |
| Pieces 12 to 16 of step 5 | Somebody who left a list could bring keys and a new name with them, and with that lock the others out of it | Whoever leaves can only leave ([Who can do what](11-access-and-sharing.md)) |
| Pieces 12 to 16 of step 5 | Whoever could only add to a doc could give it an end date, and with that delete it | An end date needs the right to change, on the host and in the browsers |
| Pieces 12 to 16 of step 5 | A key for the host that opened nothing stayed forever, so the pick that lets it open docs never had all of them | The host tries each key, and asks again for a wrong one |
| Pieces 12 to 16 of step 5 | Two people who typed in one note at the same time lost the words of one of them. What was typed last was lost when the page was left at once | A page puts both texts together, and tells the shell what is not saved yet ([Clashes](13-offline.md#clashes)) |
| Pieces 12 to 16 of step 5 | A card for a board that was shared or deleted meanwhile was seen by nobody else, or by nobody at all | The board puts such cards into the group, or offers to move them |
| Pieces 12 to 16 of step 5 | The question about two values came for the place of a card and showed its number. The notes of a job that never ran waited in the list | A page says for each change whether the last one wins and whether it can wait, and gives its fields names |
| Pieces 12 to 16 of step 5 | The line about the missing connection covered buttons of the page | It has a row of its own |
| Pieces 12 to 16 of step 5 | An app made with only the skill lost most of its time to one wrong example and to a question of the host that nobody had written down | Both are in the skill, with what its tests can use and how to save what people type |
| Pieces 12 to 16 of step 5 | The test instance on the live host lets nobody join, so two people cannot try the tunnel there | It has an instance of its own, which the owner allowed and which is removed at the end |
| Pieces 12 to 16 of step 5 | Going Home with a text that the browser had no room for lost it without a word | The shell asks first, and whoever stays has the text and the address as before |
| Pieces 12 to 16 of step 5 | Sharing that was cut off and tried again after a reload left an empty group with the same name | The board uses the empty group |
| Pieces 12 to 16 of step 5 | A slip of the finger on the picture cropped all slides to a tiny part | A new box that is smaller than a tenth of the picture does not count |
| Pieces 12 to 16 of step 5 | Safari’s engine holds back a form whose date was emptied by a script, although nothing is wrong with it | The form for the end date checks for itself and only holds back a date that is half written |
| Pieces 12 to 16 of step 5 | Safari’s engine cannot store a key in a session over SSH, because the login keychain is locked there, so every test that signs in fails | Its tests run on a Mac that somebody is signed in to, and those of the other two engines can run anywhere |
| Pieces 12 to 16 of step 5 | Quick tests of one host are all the same person, who then reached the limit of requests, and a test failed now and then | A test host allows more, and the helper that makes links waits |
| Pieces 12 to 16 of step 5 | In Safari a card of TodoBoard that moved up after another one was deleted stayed empty, and the first press on it was lost, because the page has browsers skip what is out of sight | Safari draws all cards, and still opens 500 of them in 0.7 s on the development Mac. A test presses the next card |
| Pieces 12 to 16 of step 5 | Something that cannot wait was refused for up to 2 seconds after the host was back, because the browser only asks that often | The shell asks once more before it refuses |
| Pieces 12 to 16 of step 5 | After the host stopped in the middle of a search for slides, the page could say for 2.5 minutes that the slides are being looked for | The page takes the place of its own search if it knows that it ended |
| Pieces 12 to 16 of step 5 | In a real lecture that goes back and forth between the slides and a camera, VideoToSlides found 3 of 48 slides, because all of it counted as camera | What stands still between the shots is a slide, because a person never does. The movement of a camera no longer counts as that of a speaker in a corner, and the note for a restart is half as large |
| Pieces 12 to 16 of step 5 | On the live host the second of two new people got a blank page. Each file of the shell counted toward the 600 requests a minute of an address, so everyone there was locked out after about six pages | Files have a limit of their own, 6,000 a minute |
| Planning step 6 | The device lists and lists of members refuse a field that they do not know, so a key could not be put on them | A key, and a lambda with nobody there, has a signed text of its own ([The signed rights](steps/6.md#the-signed-rights)) |
| Planning step 6 | Sealing the subkeys with the key’s secret would need that secret again for each new group or account key | They are sealed to a key pair that follows from the secret, with what step 5 made for the host ([What a key has](steps/6.md#what-a-key-has)) |
| Planning step 6 | Every file belongs to a doc since step 3, but a lambda that may reach any site can see none | Its caller names one doc, into which it can only add ([Any public site](steps/6.md#any-public-site)) |
| Planning step 6 | Claude would see the docs of an app without knowing what their fields mean | A page can have a `guide` ([Claude connectors](steps/6.md#claude-connectors)) |
| Planning step 6 | MCP has a new version since July 2026, without sessions | The host speaks it and the two before, and keeps no session in any ([Claude connectors](steps/6.md#claude-connectors)) |
| Planning step 6 | A chain that waits for the search for slides needs more memory than the part for nested calls | That part goes from 2 to 3 GB ([Settings](steps/6.md#settings)) |
| Planning step 6 | The review of step 5 as a dishonest host was still open | The review of step 6 covers both ([Piece 16](steps/6.md#16-try-to-break-in-and-fix-the-plan)) |
| Reviewing step 6 | Claude, connected as the owner, could change every setting that was not ruled out by name, with those that open the host to others | `change_settings` has a list of what it may change, and anything else is refused |
| Reviewing step 6 | A schedule that a key had made went on after the key was stopped | It remembers its key and is paused with it |
| Reviewing step 6 | One visitor could fill the list of programs that wait for an answer, so that nobody else could connect one | At most 10 of one visitor wait |
| Reviewing step 6 | The guide of an app named collections that were left out for Claude | It gets no guide then |
| Reviewing step 6 | A dishonest host could say that a stopped key goes on, and the browser kept it on the signed list | The browser remembers what was stopped in it, takes it off, and says so if that did not work ([The signed rights](steps/6.md#the-signed-rights)) |
| Reviewing step 6 | A dishonest host could delete docs with a key that was stopped, because a deletion needed no right that still counts | The account signs again what the key deleted. Without that, a browser keeps a doc that it knows |
| Reviewing step 6 | A dishonest host could swap the IDs of two collections, or the instance of an account, before a key or a webhook got its right | Each browser remembers both, and refuses or asks |
| Reviewing step 6 | The form for a webhook or a schedule signed whatever collections the host answered with, and so did the button that allows one later | The form signs only what was picked, and the button says what it allows first |
| Reviewing step 6 | What was deleted could come back in another state than it had | The browser keeps the signature of the state before |
| Reviewing step 6 | A host that left out that somebody was removed kept them in the lists | The browser that removed them takes them off itself |
| Reviewing step 6 | The host made the secret of a key, although the plan has the browser make it | The browser makes it, and the host gets the hash |
| Reviewing step 6 | A dishonest host could switch on that notifications name what is in docs | Each browser asks for that itself |
| Reviewing step 6 | With less than 5% of the disk left, each schedule that came due was paused for good, and one for a single time never ran | It stays due until there is room. Only one whose lambda is gone is paused |
| Reviewing step 6 | One wrong reading of the clock used up reminders, and moved the next run of the others by as much | Nothing starts for 5 minutes after the clock jumped ahead, and next times that are too far away are made anew once it is right |
| Reviewing step 6 | A trigger missed entries of a drop box after the clock was set back | Each entry is later than those that a trigger has seen |
| Reviewing step 6 | A reminder was lost if the run before it under the same name still went on | It waits for that one |
| Reviewing step 6 | If the disk did not take a change of a public site, a page that was taken down stayed public, and nothing said so | The host tries again every 2 seconds, the lambda gets `is_visible: false`, and the screen says so |
| Reviewing step 6 | An update of a site that waited for its time went live although its lambda had lost the right | It is checked again when its time comes |
| Reviewing step 6 | A site that was taken out of the file and came back needed no new yes, and two sites could be allowed at one address | The yes goes with the site, and an address that is still in use is refused |
| Reviewing step 6 | A page with very many marks could use up the memory of the site server | 1,000 in a page, 20,000 files in a site, and less memory for each mark |
| Reviewing step 6 | After a power cut a new file could be missing although the database counted it | Its folder is written out too |
| Reviewing step 6 | The pages of the list of jobs repeated some and left out others | It is sorted as exactly as its places are |
| Reviewing step 6 | No test ended the host while schedules, triggers, webhooks and publishing went on | `tests/killing.js` does, with SIGKILL at random moments. In 46 rounds and about 820 webhooks nothing was lost and nothing ran twice |
| Reviewing step 6 | With a removed device, a dishonest host could sign a new list of API keys with the account’s old key, and so put in a key of its own | A list counts only if it is signed with the newest key. The browser that makes a new key checks the list before and signs it again after |
| Reviewing step 6 | With a removed device, a dishonest host could also change and delete docs by a right that the old key had signed | The number of the key that signed the right counts like that of the change itself |
| Reviewing step 6 | The host could send fields along with a doc that only the browser sets, and so switch off some of its checks | The browser takes only the fields that a host can give |
| Reviewing step 6 | The host could show one key under the name of another, so that somebody stopped the wrong one | A browser remembers the names of the keys that were made in it, and warns about each that it does not know if its list is not proven |
| Reviewing step 6 | When a key was stopped while another app was open, its docs in the first app were not signed again and counted as nobody’s | The browser signs in all apps of the account |
| Reviewing step 6 | The host could say that a change was saved already when it was not, and the browser dropped it | It counts only if the signed doc has gone on since. Otherwise the change is kept and shown as refused |
| Reviewing step 6 | The browser sent the secret of a new key to whatever name the host answered with | It checks the name first |
| Reviewing step 6 | A callback of a job ran after the key that started the job was stopped | The key is asked for again before each job and each callback |
| Reviewing step 6 | Whoever had a key could name a collection of another app in a call, and the lambda got the connected account of that app | The lambda alone says which app a call is for |
| Reviewing step 6 | A stream that a key followed went on after the key was stopped or had ended | It ends with the key |
| Reviewing step 6 | After a clock that was days behind was set right, a daily schedule ran twice | A time that had its run is left out |
| Reviewing step 6 | 50 schedules of somebody who had no room kept all others of the instance waiting | Those that cannot run are passed over |
| Reviewing step 6 | A schedule of a program outside the host went on after its app stopped listing the program | It is paused, as when the key is stopped |
| Reviewing step 6 | Messages to a webhook and notifications were given up or held back for long after one wrong reading of the clock | They wait until the clock is steady, and one with a time too far away goes out at once |
| Reviewing step 6 | Two entries of a drop box could get the same time, so that a trigger missed the second | Each is later than the one before |
| Reviewing step 6 | A site that was behind and then left the file of its app was tried again for ever | Only sites that count are tried |
| Reviewing step 6 | Publishing 10,000 new pages took longer than the 30 seconds that a lambda has | Their files are written four at a time, and the folder is made to last once for all of them |
| Reviewing step 6 | The host could answer a new shared doc with the ID of another one, and the browser shared that | The browser picks the ID, and shares only what it just signed |
| Reviewing step 6 | An answer that was held back could bring a stopped key back into what a tab knows | A list is compared with what is known when it is taken, and never replaced by an older one |
| Reviewing step 6 | A dropped change counted as saved if somebody else had changed the doc since | It counts only if the doc or a signed note has its action, or the doc is already as the change makes it |
| Reviewing step 6 | The host could name any earlier action as the next one to undo, and the browser took that back | A tab knows what was done in it, and asks before it undoes anything else in end-to-end docs |
| Reviewing step 6 | An import took the host’s word that no doc here has the same ID, and took unsigned docs into end-to-end collections | The browser looks itself, and asks before it takes in what nobody signed |
| Reviewing step 6 | The warning about unknown keys went by the list that the host showed | It goes by what was signed, and says so if there is no proven list |
| Reviewing step 6 | A lambda’s own retry key gave a narrow API key what a wider one had got | The answer is kept for the same key with the same reach |
| Reviewing step 6 | Slow senders to one webhook address held up all others | No turn is taken while a body comes, and each webhook has a few of its own |
| Reviewing step 6 | Each entry of a drop box read all that were there, and nothing else could be saved meanwhile | The newest time is remembered |
| Reviewing step 6 | An address that never answers held up the messages to all other webhooks for minutes | Each webhook is sent to by itself. After one that failed, the others for it wait too |
| Reviewing step 6 | A run that was missed while the clock was behind was not made up for | It is made up for once, as after any other break |
| Reviewing step 6 | One webhook of the owner could fill the line of jobs for everybody | 200 jobs of one webhook wait or run at most |
| Reviewing step 6 | The host could name a private group as the group of everyone, and the browser let people into it | The browser works out which group that is |
| Reviewing step 6 | The host could say that a manager was gone, and the browser made a reader the manager | It asks, unless it knows by itself who is gone and who is next |
| Reviewing step 6 | The host decided what somebody who came with an invite may do in a group | The invite says it, sealed, and whoever is in the group already keeps their right |
| Reviewing step 6 | What a stopped link or a former member had could go on opening new docs, if the host did not say that a new secret was due | The browser works that out from the signed lists and from the links that it made or stopped |
| Reviewing step 6 | Undoing a deletion, going back and restoring could bring back an older state than the last | Only the state right before it is taken |
| Reviewing step 6 | A redo took the notes of the first time, and applied the wrong step | Only those of the step right before it count |
| Reviewing step 6 | An undo could take people off a doc that it had nothing to do with | A tab knows whom it gave what, and asks about anything else |
| Reviewing step 6 | The host could say that it took a list with a new secret and keep the old one, and the browser did not make another | The browser looks whether the list is there before it counts, and says so if it is not |
| Reviewing step 6 | With the secret of a stopped key, a dishonest host could sign notes, and so have an undo write what it wanted, or a dropped change count as saved | A note of a key counts for nothing that was done in a tab. The doc says who made its last change, and anything else by a stopped key is asked about each time |
| Reviewing step 6 | It could also make an old copy of a doc with such a key, and going back brought that in | Old copies say if a stopped key signed them, and the person is asked before one comes back |
| Reviewing step 6 | Undoing that somebody got more could take away all that they had | The tab knows what they had before, and asks if the host says something else |
| Reviewing step 6 | A browser could forget which state a deleted doc had, if the host gave it again | It keeps that for as long as the doc is deleted |
| Reviewing step 6 | On a full disk every job that waited failed for good, also webhooks that were answered with 200 | A job that cannot be saved as running goes back in the line. The jobs of that instance wait until something can be saved, which is tried every 10 seconds |
| Reviewing step 6 | On a full disk a message that was delivered went out again every second | The host remembers what was sent, and only tries to save that again |
| Reviewing step 6 | On a full disk the lambda that a job calls back was forgotten | It is kept with the end of the job, however little room there is |
| Reviewing step 6 | A webhook that was removed could go on through jobs that its lambda started | Each job that goes back to a webhook looks before it runs whether that is still there, on, and reaches no less |
| Reviewing step 6 | After a restore, messages to webhooks went out again that had waited when the backup was made | They are dropped, and the restore says how many. It now also says how many schedules had a run that was due |
| Reviewing step 6 | Eight slow webhooks held up all others for as long as they had messages | They take turns |
| Reviewing step 6 | A long write in one instance held up the jobs of all others | Nothing is locked while the start of a job is saved |
| Reviewing step 6 | One webhook with a large size could take the memory of all incoming ones | Each has 40 of the 62 MB at most, which is one request of the largest size |
| Reviewing step 6 | A message with some control characters did not arrive as it was signed, and a very large one did not go out | The body goes to curl through stdin as it is |
| Reviewing step 6 | The end of a job that waited for room was not saved when the host stopped, so the job ran twice | It is tried once more at the stop |
| Reviewing step 6 | One sandbox could take all connections to other sites | Each has 128 of the 256 at most |
| Reviewing step 6 | With a dishonest host, an undo took back a change by the note of somebody else, or of a removed device, and so wrote what that says | A note about the newest state has to be from whoever signed it. Those by others are refused in an undo, and the person is asked about those with an older key |
| Reviewing step 6 | Going back or restoring could bring back a state that a removed device made up later | The browser asks, unless it saw that state itself |
| Reviewing step 6 | What somebody did who may only add, and did more than that, came back when the doc was deleted and restored | The last good state comes back |
| Reviewing step 6 | A batch with two changes of one doc counted as saved when the host had kept the first only | Each change has to show at a revision of its own |
| Reviewing step 6 | A doc of a stopped key whose time was over kept a new browser from opening the collection | It counts as over, and nothing is shown of it |
| Reviewing step 6 | The browser said that a share was undone though the host had left it | It looks at the signed list after that, and says who still has it |
| Reviewing step 6 | An undo could give a doc an end that only the host had named | The person is asked, with the time |
| Reviewing step 6 | A script could name a lambda of another app to be called back, which then ran with the connected accounts of the first app | Both have to be of the same app |
| Reviewing step 6 | A webhook that was answered with 200 could still fail for good, when the disk was full only while its job began, when a retry found it full, or when there was no sandbox for a moment | The job waits in the line again. Without a sandbox it rests for ten seconds, twelve times at most, and is in nobody’s way |
| Reviewing step 6 | When more than 100 jobs ended while the disk was full, the others ran after a restart, also those that somebody had cancelled | Every end is kept until it can be saved. Only what came out of them has a limit, 64 MB together |
| Reviewing step 6 | The host did not start on a full disk | It starts. Commands on its socket work once there is room |
| Reviewing step 6 | What ran for a webhook could still save something after that was removed | Its keys end with it, as those of an API key do |
| Reviewing step 6 | A job in an instance that was removed still called its callback | It calls nothing back, and what waits there is cancelled |
| Testing step 6 | An import that was opened again right after a wrong passphrase was sometimes refused as still being worked on | The host waits a moment for the work before to end |
| Reviewing step 6 | All messages that waited for an outgoing webhook were read each second, so large ones could use up the memory | Each is read once for its name, and only a few megabytes of them at a time to be sent. They count for the storage of whoever started the job |
| Reviewing step 6 | One message that a service refused held up all others to it, for hours | The next one goes in its place. All of them wait only if nobody answers or the service is busy |
| Reviewing step 6 | Silent senders to one webhook address could take the memory of everybody who is signed in | All incoming webhooks together have a part of their own |
| Reviewing step 6 | What had come in for a webhook still ran after the webhook was removed, turned off or allowed less | It is cancelled |
| Reviewing step 6 | The end of a job that came while the disk was full was lost, and the job ran again after a restart | The host keeps it and tries again every 10 seconds |
| Reviewing step 6 | After a start on a full disk no schedule ran until somebody saved something, and one broken trigger held up the others | The host looks again after 10 seconds, and each trigger stands alone |
| Reviewing step 6 | If a lambda ended just when a call that it had made arrived, no lambda of any app could start until the host was restarted | That call waits like any other |
| Reviewing step 6 | The host ended when it could not write a line of its log, for example on a full disk | It goes on without the line |
| Reviewing step 6 | After a device was removed, shared docs and groups kept their secrets, so whoever had that device and a copy of the host’s data could open new shared docs too | Every list with somebody on it who has new keys gets a new secret, from the first browser of somebody who manages it. The host says so, and each browser also works it out by itself |
| Reviewing step 6 | With a removed device, a dishonest host could put a new version at the end of a list, with a secret that it knows | Nothing is sealed under a list until its last version is proven by the newest key of whoever signed it. Otherwise the person is asked first, and a yes also makes a new secret |
| Reviewing step 6 | With a removed device, a dishonest host could make a view link that got the keys of a list | A link gets new secrets only if the newest key of its maker signed it, or if the browser saw it when that was so. The browser that makes new keys signs its links again |
| Reviewing step 6 | With a removed device, a dishonest host could vouch for a person who does not exist, and they got the secret of everyone | Only the newest key vouches for somebody. The browser that makes new keys vouches again for those it knew |
| Reviewing step 6 | A dishonest host with a removed device could show another text of a person’s newer keys | A browser also remembers the newest text that it saw, and everything later has to follow from it |
| Reviewing step 6 | Once a dishonest host had said that a doc was lost, the browser forgot who could change it, and took a version by a removed device | It keeps who signed it last and with which key |
| Reviewing step 6 | When the owner had picked that API keys open nothing, a dishonest host could keep a key going by leaving out its right | Everything on the signed list counts as a key unless its text shows that it is of a lambda |
| Reviewing step 6 | A new API key for one app also opened collections that a dishonest host had added to that app | The form names every collection that the key will open, and whether it can change it |
| Reviewing step 6 | Answers to Claude that nobody read were not counted, so one person could use up the memory of the host | They count as all other answers do. Any connection ends when the other side takes nothing for a minute |
| Reviewing step 6 | Bodies that never ended, sent with one API key or connector, kept everybody out who is signed in | A key counts for its person, in memory and in threads, like one of their browsers |
| Reviewing step 6 | A lambda could take all threads of the host by asking for a token of a service that does not answer | One call asks and the others get what comes of it. At most 60 wait, and 16 for one account |
| Reviewing step 6 | One slow visitor could take every place of the server of the sites | There are 300 places. Once half of them are taken, nobody gets more than 50 |
| Reviewing step 6 | The sites counted each IPv6 address by itself, so one network got as much as it wanted | A /64 counts as one visitor, as in the host |
| Reviewing step 6 | One update of a site that could not be saved held up those of the others | The others go on, and the error is still in the log |
| Reviewing step 6 | A dishonest host could leave out the newest key of somebody, so that an older one counted as the newest | Every account has a key for each one of its person, so one that is missing shows. Somebody whose keys are not shown or are wrong proves nothing |
| Reviewing step 6 | With a removed device, a dishonest host could let somebody into a list who then proved the forged version | What is proven goes forward from the last version that was. Only somebody who managed that one can prove those after it |
| Reviewing step 6 | An invite that a removed device had made still vouched for whoever joined with it | An invite from before the newest key counts if this browser made it. Otherwise the person is asked whether it is theirs |
| Reviewing step 6 | A removed device could sign another mode with the number of the newest one, and a mode that the host said it had not taken could come back | The browser keeps the signature of the mode along with its number, and never uses a number twice |
| Reviewing step 6 | A doc that was written after a removal could still be changed with the older key | A browser notes when it first heard of a newer key. A change with an older one that comes after that is refused, and one by an API key or a lambda is asked about |
| Reviewing step 6 | When a browser made room, it forgot who had signed its docs | It keeps the same as for a doc that the account lost |
| Reviewing step 6 | The yes to a list was for whatever was there when it came | It is for the version that the question showed. If there is another one by then, it asks again |
| Reviewing step 6 | When the host refused a new secret after a removal, the browser went on under the one that the device had | Whoever manages the list gets it a new secret before anything is saved under it, and is asked if that does not work |
| Reviewing step 6 | The browser that removed a device signed everything again, also what that device had done | It does that only for what was done in this browser, and asks once about the rest. After a no the links end |
| Reviewing step 6 | curl took `[1-1000000000]` in the push address of a member, or in a webhook, for a billion addresses. Nobody else’s notifications or webhooks went out, and the host flooded whoever that was | The host starts curl in one place only, `src/curl.rs`. One address is one request, and little of an answer is read |
| Reviewing step 6 | Downloads that nobody read, with one API key, took all the memory for files | Files count for the person like answers do, so the last quarter is left for the others |
| Reviewing step 6 | Senders that hung up got past the limit for webhooks that wait for a lambda | A request has its place until its lambda is done |
| Reviewing step 6 | A restore brought back the old address of an incoming webhook that had been renewed, removed or turned off since the backup. It was the same with outgoing webhooks, open drop boxes, connected services and the owner’s yes to a public site | The list of access has all of them. A restore removes, turns off or closes what did not stand any more, and says how many that were |
| Reviewing step 6 | A member could fill the disk and the memory of the host with API keys and long names in them | A key has 64 KB at most, and somebody who is not the owner has 100 keys at most |
| Reviewing step 6 | One member with several API keys could take every place for files that come in pieces | One account has 16 of the 64 places, and only a good piece keeps a place |
| Reviewing step 6 | Once a browser had forgotten a doc, because it made room or the host said that the doc was lost, a removed device’s key could change that doc or put another one under its ID | The browser keeps when it last had every change, and takes nothing with an older key that came after that. That the host calls a list lost counts only if its newest signed version says so too |
| Reviewing step 6 | After “End them” the links of a removed device still worked, and nothing said so | They end, also from the host’s own screens. If one does not, the person is told and asked again |
| Reviewing step 6 | Leaving a page while the shell asked something counted as a no, and that no was kept | Only a button is an answer. Anything else is asked again |
| Reviewing step 6 | A restore put pages back on the internet that were taken off a public site since the backup, and an update that was cancelled went live | The list of access says what each site shows and which updates wait. A restore takes everything else down, also out of the older versions if it was forgotten there |
| Reviewing step 6 | A member could store up to 16 times their limit, with many files that were not whole yet | What all open files of an account take counts together, piece by piece |
| Reviewing step 6 | A restore brought back the old secret of an outgoing webhook | The list of access stands for the secret too |
| Reviewing step 6 | Docs without a signature got past the checks for older keys: a host could put one in place of a signed doc, say that it was deleted or had expired, or give it an old number | A browser remembers that a doc was signed or sealed, and asks before it takes anything less |
| Reviewing step 6 | A new doc under the account’s own older key was taken or refused without a word | The browser asks, and says that it can come from a device that was removed |
| Reviewing step 6 | A host could set the time that a browser remembers for a list into the future, so that later checks took too much | A time that has not come yet counts as now |
| Reviewing step 6 | A picked collection could be another one under a name that the browser knew | It asks if a collection that it knows has another name now |
| Reviewing step 6 | While the question about a removed device was open, links did not show what was new | Links that need no answer get the new secret before the question |
| Reviewing step 6 | A file in pieces could not go on after a piece for which there was no room | The same piece can come again |
| Reviewing step 6 | A page that a redirect had taken down was public again after a restore | Files and redirects have marks of their own |
| Reviewing step 6 | A list of access that arrived without the host hearing of it could bring back a stopped key | Another one always comes after it, until the host hears that one arrived |
| Reviewing step 6 | Somebody who deleted docs all the time kept every backup from being made | A list of access has only every other turn, as long as there is more to send |
| Reviewing step 6 | A restore brought back the old key of a service that was connected anew, and what an incoming webhook could do before | The mark of a service has the time of connecting, and that of a webhook has its limits |
| Reviewing step 6 | A host that stopped while an import replaced an app forgot its settings from before | They are saved before the app is, and so is the ID of each collection |
| Reviewing step 6 | A copy of a repo that a power cut damaged never healed | Locks that were left are removed, and a damaged copy is made anew |
| Reviewing step 6 | A file with another name among the lists of access could win, or fill the report | Only names of 12 digits count, and a gap is one line |
| Reviewing step 6 | What was published is marked by path, which takes about half a second for 200,000 paths | It stays so. No site here is near that size |
| Reviewing step 6 | A dishonest host could give the account of somebody known to another person, and get what was shared with them | Each browser remembers whose an account is |
| Reviewing step 6 | A home screen without an account made the browser forget which revisions it had seen | It keeps those, and only drops what was in the docs |
| Reviewing step 6 | After the yes to going back, the host could have something else changed | Only what was asked is saved, and the question names what is deleted |
| Reviewing step 6 | The command for Claude Code could carry a command of the host | Only an address and a key of plain letters go into it |
| Reviewing step 6 | The question about another collection did not name the one that the browser knew | It names it |
| Reviewing step 6 | Whoever is on the way could answer a client in place of the person | The link has a proof that goes over no network, and the answer has to have it |
| Reviewing step 6 | A clock that was ahead once could lock an honest person out | A time that has not come yet does not count |
| Reviewing step 6 | A host could name another person behind an account, and the link that brings back their docs would open those of somebody else | The keys that the person signed say whose an account is. Without an account in that instance, it asks |
| Reviewing step 6 | Somebody shown as they were before a device was removed still vouched for others, and so did somebody who was removed | Neither counts as a voucher |
| Reviewing step 6 | A host could swap the names of two people or groups, so that a doc went to the wrong one | Each browser remembers the first name of everybody, and asks before somebody with another one gets anything. So it does if two have the same name |
| Reviewing step 6 | Removing somebody could take somebody else off every list | The person who was opened counts, and their other accounts only if the keys agree |
| Reviewing step 6 | A host could say that everyone sees the new docs of a private collection | Each browser remembers who sees them, and asks if that changed |
| Reviewing step 6 | Going back could take another state than the page had shown, or say that it was done when the host had left something out | It compares both |
| Reviewing step 6 | Somebody who uploaded all the time kept the backup of the night away, or broke it by deleting a file that it needed | What waits when its time comes goes first, and nothing later does. Its files are held on the disk |
| Reviewing step 6 | A host that stopped between two notes about a list of access left out what was deleted for good, so a restore brought it back | The next list has it again |
| Reviewing step 6 | A file deleted for good at once, without the trash, came back with a restore | It is on the list of access too |
| Reviewing step 6 | Taking back many items of a large list could hold up everybody in the instance for 20 seconds | It finds each item at once, and there is a limit for one doc |
| Reviewing step 6 | Somebody who deleted all the time could have one list of access made after the other | There are at most 5 in 5 minutes |
| Reviewing step 6 | Undoing an import threw away what was changed in the settings of the app since | They stay, and the import says so |
| Reviewing step 6 | Two lambdas could get the same tool name for Claude, and one was missing | Both get a name of their own |
| Reviewing step 6 | Somebody who was taken out of a group came back without a question if the host said that their invite still waits | Only who was never in the group comes in without one |
| Reviewing step 6 | Swapped names still worked for taking somebody off, adding to a group, an invite and a view link | Whatever changes a list asks about each name on it that does not fit, and about the group itself |
| Reviewing step 6 | A name with an invisible sign or with letters of another alphabet looked like a known one, without a warning | Names are compared by how they look |
| Reviewing step 6 | The host could call one person “Everyone” | Only the group whose ID follows from the instance is that |
| Reviewing step 6 | With the names of two own accounts swapped, a key opened the wrong one | A browser remembers those names too, and asks |
| Reviewing step 6 | An import of end-to-end docs went by what the host said of who had them | It goes by the signed lists in the file, and asks before docs go to everyone |
| Reviewing step 6 | Going back left out a doc without a word if the host did | The browser compares with what the page showed |
| Reviewing step 6 | One undo of many changes to a large doc could take more memory than the host has | The changes are read one by one |
| Reviewing step 6 | Looking at an earlier moment of a long list took all threads for many seconds | It has the limit that an undo has, and people take turns |
| Reviewing step 6 | Somebody in two instances could keep a file of others out of the backup unnoticed | The name of a file there stands for its instance too, and what it is is compared |
| Reviewing step 6 | Somebody who uploads and deletes files all the time could still keep the nightly backup away | Whatever is deleted while a backup or an export reads the databases stays on the disk until that is done |
| Reviewing step 6 | An old backup with the name of the newest was put back without a word | The restore compares the name with the moment in it |
| Reviewing step 6 | A stop at the wrong moment left the old app after an import that replaces it, and the import said it was done | It is replaced after the start |
| Reviewing step 6 | A lambda could take the tool name of another one | Names that look like a changed one are changed too |
| Reviewing step 6 | A host that ended a session made the browser forget which keys were stopped, which names it knew and which revisions it had seen | That memory stays for the next sign-in to the same host. Only signing out on purpose or removing the device ends it |
| Reviewing step 6 | A list of members from another browser brought a stopped key back, and this browser believed it | A browser that took a key off a list remembers that, whatever a later list says |
| Reviewing step 6 | The host could call the group of everyone by another name, or another group everyone | The browser works out the ID of that group itself, each time |
| Reviewing step 6 | After undoing a share, somebody that the host called the owner still had the doc, and nobody was told | Whoever still has it is named, the owner too |
| Reviewing step 6 | With the names of two instances swapped, an invite went to the wrong one | A browser remembers the names of instances too, and asks |
| Reviewing step 6 | The host could change a name while a question about it was open, and the yes counted for the new one | A yes counts only for the name that was shown |
| Reviewing step 6 | Going back told the person of other people’s changes only if the host did | The browser looks at what it knows itself, and asks |
| Reviewing step 6 | One undo of many small objects took gigabytes of memory, because only commas were counted | Objects count for what they take, and what an undo holds is part of the memory for answers |
| Reviewing step 6 | One member could fill the line of jobs, so that nobody else could start one, and neither could the owner | Whoever has a quarter of the line leaves the last quarter to the others, and 250 more places are the owner’s |
| Reviewing step 6 | A look at several docs at an earlier moment had no limit of time, and one person could take both turns | It looks at the clock before each doc, and nobody has both turns |
| Reviewing step 6 | A scheduled run that was given up when the host started told nobody | It counts as a failed run, and the person hears of it |
| Reviewing step 6 | A new recovery key made right after a list of access was missing from the backup for 5 minutes, so a restore in that time did not know it | A few lists can follow each other at once. Only more than 5 in 5 minutes wait |
| Reviewing step 6 | At an app’s own address the host could say that other people use the computer, and the browser forgot all it knew there | The browser tells that itself, inside the sealed pass |
| Reviewing step 6 | After `host start-over` the owner’s own browser refused the new list of devices at the next sign-in | It goes on from the new list, and asks about an older one where it refused before |
| Reviewing step 6 | A yes to “The host was restored” also brings back a key that was stopped on another device, and the question did not say so | The question says it |
| Reviewing step 6 | The choice that apps may name what is in docs also counted for the next person in the same browser | It ends with the session |
| Reviewing step 6 | The new limit of an undo refused honest changes of many small items | The host counts its own parts of a note for what they take |
| Reviewing step 6 | One action could grow to hundreds of thousands of changes. Looking at it took more memory than the host has, and undoing it kept everybody from saving for 10 seconds | An action has at most about 10,000 changes or 50 MB of notes, and goes on as the next one. What a look reads counts as memory for answers |
| Reviewing step 6 | Going back to a moment looked for what to do while nobody else could save | It looks first, and holds others up only while it saves |
| Reviewing step 6 | Many tiny changes took ten times the disk that was counted for them | Each change counts 1 KB more |
| Reviewing step 6 | A removed device and the host could go on from an older list of devices until it was longer than the one that the browser knew, and it was believed at the next sign-in | A list has to follow from the one that the browser knew. If not, the person is asked |
| Reviewing step 6 | The host could say that a share was undone and leave it, if it named another action or the tab had loaded again | The browser loads the doc and looks at who has it, also for what was shared last in the tab. What it cannot check, it says |
| Reviewing step 6 | Two tabs that signed in at the same moment could leave a browser without keys, and no link helped after that | The keys of each tab wait in a place of their own. Without keys, a browser counts as signed out |
| Reviewing step 6 | A host that said it was never set up got new keys from an owner whose browser knew it, and no word about that | The browser asks first |
| Reviewing step 6 | Undo after giving a doc away undid what was before that | It says that giving away cannot be undone. The next press goes on |
| Reviewing step 6 | “Undo the rest?” was asked with no rest left | Nothing is asked, and it says that the doc stays as it is |
| Reviewing step 6 | Two “go back” at the same moment, or one with an undo, took the same changes back twice, and nobody was told | It looks again right before it saves whether somebody else changed the same, and begins anew then |
| Reviewing step 6 | Deleting a doc with 200,000 changes for good kept everybody in the instance from saving for 8 seconds, and so did clearing away old changes | At most about 2,000 changes go at once. The rest does not count any more, and goes in further steps within a minute or so |
| Reviewing step 6 | A lambda that may publish could put 500 pages of 16 MB into the memory of the host with one call | Each page is on the disk before the next one is read, and counts as memory while it is read |
| Reviewing step 6 | An undo and a redo with the same two IDs, again and again, became one action of 100,000 changes | An undo that was itself taken back does not go on. The next one is a new action |
| Reviewing step 6 | Deleting all files of a trash for good, or many entries of a box, had no limit of time | `files.purge` says `more` after half a second, as `docs.purge` does. A call deletes 500 entries at most |
| Reviewing step 6 | “Undo” of a share could take a person away whom another share had also let in, and a share that was left did not say who has the doc | Taking back a share is noted apart from the people who were agreed to, and what is left is always named |
| Reviewing step 6 | A page could bring the shell to the front, or open a question of the shell, right where somebody was about to press | Buttons of the shell rest for 0.7 seconds when it comes to the front from outside, and a held Enter counts once |
| Reviewing step 6 | A link of another person for the same app mixed the devices and lists of two people in one browser | The browser keeps the person with the list of devices. Another person begins anew, and a tab of the one before can save nothing |
| Reviewing step 6 | Going back over changes from a page with a very long address took more memory than the host has | The address is in memory once, and each doc that is looked at counts |
| Reviewing step 6 | One entry in a full drop box read all that is in it, and so did each look at the boxes | A box knows how many entries it has and when the newest came. Names are read without what they hold |
| Reviewing step 6 | Emptying a trash read all drop boxes, or all files of a doc, for each one that went. Others could not save for up to minutes | The boxes are read once, a file knows its small copies, and the host lets others save after a quarter of a second |
| Reviewing step 6 | A page could ask for undo many times, and those that still waited when the person went on took back settings of the host, or what was made in another app | Each press counts only for the app or the screen where it was made. What a page asks never reaches the settings |
| Reviewing step 6 | A link for one app without keys left the docs of the person before in the browser, sealed | Nothing says who came with it, so it counts as somebody else, and the docs go |
| Reviewing step 6 | While many deleted docs were being cleared away, one undo looked through all of them again for each action before it, and kept others from saving for 10 seconds | It asks only for the few that it needs, or reads them once |
| Reviewing step 6 | One new entry in a full drop box made each trigger read all of the box, and the schedules of everybody waited | The entries of a box are also kept by their time, so that a trigger reads only the new ones |
| Reviewing step 6 | Buttons that rested could not be reached with the keyboard | They keep the focus and say that they do nothing yet |
| Reviewing step 6 | Emptying the trash went through everything of others while all who save waited, also for somebody who may delete nothing | It looks for their own first, while others go on saving |
| Reviewing step 6 | With a broken or made up link for one app, the next person in a browser could still read docs without a connection that the one before had open there | What the one before left goes before the new keys count, whatever the link brings |
| Reviewing step 6 | A host that says the owner starts over was believed without a question | A browser that knows the owner's devices asks first |
| Reviewing step 6 | One person could make any number of drop boxes. Each use of one reads all, so others waited for up to 13 seconds to save, and the schedules of everybody waited too | One account has at most 1,000 boxes in an instance, its calls about boxes and links wait for each other, and all triggers of a round share one look at the boxes |
| Reviewing step 6 | A removed collection went for good in one piece. With 300,000 docs, nobody else could save for 7 seconds, and it took 400 MB | It goes in steps of a quarter of a second. After the first it cannot come back, and if the host stops, the rest goes the next time |
| Reviewing step 6 | An undo went through the newer actions of which nothing is left while others waited to save | It looks for them while others save, and remembers which were empty |
| Reviewing step 6 | Clearing away many deleted docs read the list of all of them in each step | Each step reads only the few that it takes on |
| Reviewing step 6 | The browser of a member, and that of an owner at a shared computer, still believed a host that says the owner starts over or never set up | The list of the session counts too: a member is told that the host is not right, and the owner is asked |
| Reviewing step 6 | A trigger whose collection was deleted for good kept every other trigger of its instance from running | It is paused by itself, and its person is told |
| Reviewing step 6 | After the clock had been ahead, a trigger that was resumed or made anew ran again for old entries of drop boxes | It begins after the newest entry that is there, whatever its time |
| Reviewing step 6 | A restore deleted a collection that had come back with an import after it was deleted for good | The import notes that it is back, and the files of the backups say so too |
| Reviewing step 6 | One failure while something in the trash was cleared away kept the rest waiting for an hour | Each goes by itself |
| Reviewing step 6 | A host could name another address for a view link, and the browser took the key of the doc there | The link opens where it was made, and its key goes to no other address |
| Reviewing step 6 | A member who had just signed in again still believed a host that says the owner starts over or never set up | Whoever was here before counts too, so the browser asks |
| Reviewing step 6 | Changes that waited were marked as refused when somebody else signed in in another tab | They go on waiting until their maker is back |
| Reviewing step 6 | Two tabs of a new browser that opened an app at its own address at once ended at the sign-in screen | The second one goes on with the session that the first one got |
| Reviewing step 6 | A trigger missed a new doc if an entry of a drop box was deleted at the same time | Docs and entries are compared apart, and deleted entries do not count |
| Reviewing step 6 | A collection, an app or an instance could be deleted for good just after it was brought back, while the trash was cleared | Each is looked at once more in the moment it goes, and one that came back stays |
| Reviewing step 6 | A webhook of a repo that is not there was refused sooner than one that is, which told their names | Both are read to the end first |
| Reviewing step 6 | When the host gave another of the person's own accounts than was asked for, a key or a change that waited got the docs and the signature of that one. An honest host does that too if the account cannot open the app any more | The browser compares the account each time it opens a page or renews its key, and does nothing with another one |
| Reviewing step 6 | A host that was there but never took what waited went unnoticed, and one page that could not send held up all others | The line says so after 10 seconds, with the reason, and the others are sent |
| Reviewing step 6 | A change of docs that the host can read was refused instead of waiting while somebody else was signed in | It waits, as the others do |
| Reviewing step 6 | A restore brought back an instance that was deleted for good or put away after the backup | The list of access says which instances there are. A restore deletes or puts away the others, and an app that only a deleted one had goes into the trash |
| Reviewing step 6 | A doc in an import file with the last time that a calendar has made its collection fail, and ended the thread that clears the trash | Times are added without going past the end, and a panic ends only the one round of a thread |
| Reviewing step 6 | A change that was refused showed only in its own app, so nobody saw it if that app did not open any more, or had an address of its own now | The line about changes is on every screen and counts those of all apps. Before an app opens at its new address, the shell asks |
| Reviewing step 6 | A host could show a file that it made up in the trash of an end-to-end collection | The browser asks the doc for the key of the file, also in the trash |
| Reviewing step 6 | A change that was left out was saved later, if the browser could not write at that moment | It says that it could not take the change out, and the change stays on the list |
| Reviewing step 6 | Undo in the bar, a look at an earlier time and the line about changes of others loaded a page again, and what was typed there and not saved yet was gone | The page saves it first, as when the person leaves. If it cannot, the person is asked |
| Reviewing step 6 | A tab that was open while somebody else signed in with another one went on with what the first person had waiting there, and showed it to the second, who could delete it | Each sign-in has an ID. A tab whose person is not the one of the newest begins anew, and what waits stays for its own person |
| Reviewing step 6 | A schedule found its app by name, so with two of one name a change could go to the wrong one | It has the ID of its app |
| Reviewing step 6 | After an older backup was put back, an import could bring the list of what an account signed for its API keys without the rights that it names. The key opened nothing any more, and no other could be allowed. An export of one app had the same gap | The list comes with all of its rights, or not at all, and the check of a restore compares them |
| Reviewing step 6 | A made-up import file could name an action that goes on in itself, so that no save ended, and numbers that no counter goes on from | An action only goes on in a newer one. Sizes and counters are worked out again, and a number that is too large is refused |
| Reviewing step 6 | An import took a doc by an API key whose right was signed with a key that nobody here knows | It stays out |
| Reviewing step 6 | An import file with a list that names itself as a group ended the whole host as soon as its preview opened | What is on a list has to be a group, which has none in it, or the file is refused |
| Reviewing step 6 | An import file could bring a group that nobody signed, as if an admin had named it, and make it the group of everybody | A list of the host is never a group. That an admin named one does not come along, so an admin names it again, and the group of everybody has one ID only |
| Reviewing step 6 | An import file could put a list of rights that nobody signed in the place of an account’s own, and its API keys stopped for good | The signature of each is checked, and one counts only if it is by a key that is here too |
| Reviewing step 6 | One app file that could not be read stopped a whole restore | The restore says which one it is and goes on, and the host leaves that app out until its file is right |
| Reviewing step 6 | An answer without sense for one app kept the changes of all others waiting | Only that app waits |
| Reviewing step 6 | A tab of somebody without a signed list, such as after a PIN or a password, went on as the person who signed in in another tab. A new password was set on the wrong account | The host says who is signed in, each tab remembers it, and one that shows somebody else begins anew |
| Reviewing step 6 | At an app’s own address, new keys closed the page and what somebody was typing was gone | The page stays with a line that says so, and closes when the person presses and says yes |
| Reviewing step 6 | A file sent again with the same idempotency key counted as done, although the first try had failed and there was no file | The key is saved together with the finished file. Until then the same request is refused or begins anew |
| Reviewing step 6 | The import of an older export gave its history to docs that were newer, if the own history had run out | History comes along only where nothing was ever done |
| Reviewing step 6 | An import file could name actions that it does not have, and undo stopped at them | What points to the actions is made again from the actions themselves |
| Reviewing step 6 | What was left of a restore that had stopped at its very end made a later one do nothing | The host removes it at the start |
| Reviewing step 6 | With two setups open at once, the second showed a recovery key that opened nothing | It says so, and this browser goes on with the first |
| Reviewing step 6 | A lost answer, or a browser without room, used an invite up | The browser sends the same again for an hour, and the host answers once more |
| Reviewing step 6 | Changing a schedule whose lambda was gone picked another one | It says that it is not there any more, and is not saved until somebody picks one |
| Reviewing step 6 | After undo without the host, a page that does not listen went on showing the old text | It is loaded again, from this browser if the host is away |
| Reviewing step 6 | A page kept by the version before did not say whose it was, so somebody else who signed in in another tab could see and drop what waited there | A tab that shows anything of a person checks it, also if it does not know who that is |
| Reviewing step 6 | A browser that was full only at the end of joining lost the keys that waited, and coming back with a wrong PIN replaced them | They stay until the others are saved, and coming back has keys of its own |
| Reviewing step 6 | After a lost answer, a changed name or PIN was sent to join and counted for nothing, without a word | Both stay as they were sent until the host has answered |
| Reviewing step 6 | An import file could have marks that ended every later clearing of the history, or hid what was done afterwards | A mark that names nothing is left out, and none counts for more than what came along |
| Reviewing step 6 | An import that had stopped right before its history came said that it was done, without the history | It is brought when the import goes on |
| Reviewing step 6 | An undo that gave up wrote the action back as it was before, so what joined it meanwhile was not counted, and its history could go too early | It reads the action again before it writes, and an action goes only with its last part |
| Reviewing step 6 | A push that did not go live left its images on the disk | The next push removes them before it looks for room |
| Reviewing step 6 | A commit made while the images were built was pushed without images | It gets its own before the push |
| Reviewing step 6 | A page at an app's own address that stayed open for unsaved text closed by itself once the save had failed | It stays until the person goes on |
| Reviewing step 6 | A second invite opened in the same tab was ignored, and joining used the first | Another link always loads the page anew ([Two rules](#two-rules-that-keep-things-apart)) |
| Reviewing step 6 | Two people who joined one after the other in one tab got the same recovery key, which then opened only one of their accounts | Each time that a key is shown it is a new one, and the host refuses one that is on the list of somebody else |
| Reviewing step 6 | A second link opened while the first waited for a code had a button that did nothing | Another link always loads the page anew |
| Reviewing step 6 | Clearing away old changes never ended if an action had more parts than it had counted, and nobody else could save | It goes by the parts that are there |
| Reviewing step 6 | A batch that changed a doc and closed it never ended | It is refused |
| Reviewing step 6 | Some places in the host saved a record as they had read it a moment before, so what somebody else had saved in between was gone: imports, jobs, notifications, alerts, updates of a site and others | All of them read it again in the same transaction, and the host’s own tests stop at any place that does not |
| Reviewing step 6 | With the settings of a collection open twice, the second save took back the first, and a collection that was just removed came back until the next restart | The save counts only if nobody changed or removed it since, and else says so |
| Reviewing step 6 | Clearing the trash, old exports and imports, and pausing a schedule went by what the host had read before, so something that was just changed or brought back could go | Each is looked at again in the moment it goes |
| Reviewing step 6 | An invite pasted in My account of one person made another one in the same page, and a PIN typed for one invite went along with the next | A pasted invite opens as a link does, on a fresh page |
| Reviewing step 6 | Going back from the screen for a code left a button that did nothing, going back to a question about a service or a client did not show it, and a pasted link of another host kept a password from working | Going back ends the wait and loads the question again, and a wrong link changes nothing for the other ways to sign in |
| Reviewing step 6 | If the connection dropped right after somebody had joined, the screen for joining only said that it did not work | It goes on to the home screen, because they have joined |
| Reviewing step 6 | A second group with the name of an earlier one was asked about at once, although only its maker was in it, so a second board called “Trip” could not be shared until somebody answered | Nothing is asked while nobody else is in the group. The question comes once, when somebody gets into it |
| Reviewing step 6 | In Safari the first press on a button of the shell did nothing if a page of an app had been open before it | The shell takes the focus as it opens. A window that was behind another one still rests first |
| Reviewing step 6 | The buttons on the home screen that open an app with one of several accounts did nothing in the first 0.7 seconds | They never rest, as the links beside them |
| Planning step 7 | A doc’s signature names its instance, collection and account, so a move needs more than a new wrap of its key | The browser that carries a doc also signs its newest state again, with the new IDs. No format changes ([What a doc is tied to](steps/7.md#what-a-doc-is-tied-to)) |
| Planning step 7 | Two instances are two databases, so no single write can move something from one to the other | A move has a journal, writes the docs marked in the new place, and one write in the host’s own database makes them count ([The journal](steps/7.md#the-journal)) |
| Planning step 7 | The text about where something went was only for merges, but an old copy that moved has signatures from its old place too | `merged.into` is for moves as well, and also names collections and instances ([Where something went](steps/7.md#where-something-went)) |
| Planning step 7 | Nothing said who builds a `main.wasm`. A build on the host would be work for the machine that runs it | The built file is committed beside its source, and the check warns if it is older ([How a lambda becomes one](steps/7.md#how-a-lambda-becomes-one)) |
| Planning step 7 | Two linked instances can have docs with the same chosen ID, such as `settings` | A page gets the one of its own side, and the other only if it names the instance ([One view of both](steps/7.md#one-view-of-both)) |
| Planning step 7 | A running VM cannot get another disk, so a build of a dataset cannot begin in the middle of a job | The disk is there from the start of the job ([A build](steps/7.md#a-build)) |
