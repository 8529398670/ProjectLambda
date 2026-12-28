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
| 7 | The helper and its encrypted packages, moving, merging and linking instances, mirrors, public endpoints, private datasets | Everything else |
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
| Planning step 6 | The review of step 5 as a dishonest host is still open | The review of step 6 covers both ([Piece 16](steps/6.md#16-try-to-break-in-and-fix-the-plan)) |
