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
2. **Use** both apps the way they are meant to be used, on a phone and on a computer.
3. **Write down** everything that was wrong, slow or annoying, in the host and in writing the app.
4. **Fix the plan first**, then the host and the apps. A finding that changes an earlier step is fixed there, not worked around.
5. **Go round again** until the step’s “Done when” holds and a round finds nothing that changes the plan. Only then does the next step start.

- Findings are kept in a list at the end of this file, each with what changed in the plan. The list starts with the first one.
- Until step 4 is done, the host holds only test data, which can be thrown away after any change. From then on it holds real data, and the rules in [Data without versions](30-data.md#data-without-versions) apply.
- The two apps are simply changed along with the host. Nothing is kept only so that an older version of them still works.

## Build order

### 1. Smallest working host

- **Host**: the [setup](50-operations.md#setting-up-the-host) of one owner and one instance, [sign-in links](20-sign-in.md#sign-in-links) with the Sign in button, [the shell](13-ui-pages.md#the-shell) with its locked frame, the [calling contract](14-contract.md#calling-contract), collections and docs, and lambdas on the local process runner. Docs are host-readable for now.
- **TodoBoard**: one board with cards to add, edit, move and tick off. One lambda, such as sorting a list.
- **Done when**: the owner opens the app on a phone through the tunnel, moves a card, and the lambda reads and changes the same docs.

The wire format, the envelope and the algorithm ID byte are in place from here on, so later steps add to them.

### 2. Private docs

- **Host**: [end-to-end docs](31-encryption.md#data-keys-and-e2ee) as the default, the [owner key](31-encryption.md#the-owner-key) with a passkey and a printed recovery key, sign-in links that open docs, the [sealed connection](31-encryption.md#the-sealed-connection), and [keyed calls](31-encryption.md#doc-keys-in-lambda-calls).
- **TodoBoard**: the same board, now end-to-end, with search in the browser.
- **Done when**: a copy of the host’s disk and its `secret.key` shows no card text, a second device opens everything from one link, the recovery key alone gets everything back, and a board of 500 cards feels no slower than the existing TodoBoard on the same phone.

### 3. Real code in sandboxes

- **Host**: [repos](11-functions-and-repos.md#repos-and-layout), [safe releases](42-runtimes-and-updates.md#safe-releases) with rollback and the test instance, [Firecracker](41-sandbox.md#firecracker-in-docker), [image builds](41-sandbox.md#building-images), the network proxy, limits, [files](30-data.md#files) and [long jobs](40-calls-and-jobs.md#long-jobs). Also [the skill](45-building-apps.md#the-skill) and [the check command](45-building-apps.md#the-check-command), so the apps are written the way later ones will be.
- **VideoToSlides**: upload a video, watch the progress, and get the slides back as pictures. Its lambda is Python with ffmpeg, built from a Dockerfile. It runs once with a host-readable video and once with an end-to-end one, as a keyed job.
- **TodoBoard**: moves to a repo and onto Firecracker, with no change to its code.
- **Done when**: a one-hour lecture becomes slides while the live apps on the machine stay healthy, a job survives a restart of the host if it is not keyed, a keyed one fails with a clear message, and a broken push leaves the last good version running.

### 4. Safe for real data

- **Host**: [backups](36-backups-and-exports.md#backups-and-recovery) with the restore test, [app export and import](36-backups-and-exports.md#app-export-and-import), trash, [undo and history](33-undo-and-history.md#undo-and-redo), [alerts](50-operations.md#alerts), [updates of the host](42-runtimes-and-updates.md#updating-the-host) and [getting the owner back in](22-everyday-management.md#getting-the-owner-back-in).
- **Both apps**: undo, history and trash work without code of their own. VideoToSlides adds picking, cropping and exporting to PDF and PowerPoint.
- **Done when**: last night’s backup opens on another machine with every doc and file in place, a failed host update puts the old version back by itself, and the owner starts to keep real boards here.

### 5. Other people, and many accounts

- **Host**: [the owner’s own accounts](21-people-and-permissions.md#the-owners-own-accounts), several instances, roles, invites, groups and [access modes](32-access-and-sharing.md#access-modes), [live updates](14-contract.md#live-updates-and-channels), [offline](34-offline.md#working-offline), and the [overall pick](31-encryption.md#the-overall-pick) with its Security screen, [owner recovery](31-encryption.md#owner-recovery) and [host escrow](31-encryption.md#host-escrow).
- **TodoBoard**: a shared board that two people change at once, a view link, and changes made with no connection.
- **VideoToSlides**: slides shared with a group.
- **Done when**: two people on two phones see each other’s changes live, an offline change arrives without losing anyone’s work, a person who lost every device gets back in with one restore link, and both apps work on all three overall picks or say plainly what they cannot do.

### 6. Claude, and work while nobody is there

- **Host**: [Claude connectors](44-outside-services.md#claude-connectors) and [the one for everything](44-outside-services.md#one-connector-for-everything), [API keys](14-contract.md#api-keys-and-scripts), [schedules and triggers](40-calls-and-jobs.md#schedules-and-triggers), [notifications](44-outside-services.md#notifications), [incoming webhooks](44-outside-services.md#incoming-webhooks) and [connected accounts](44-outside-services.md#connected-accounts).
- **TodoBoard**: Claude reads and adds cards in the collections it was given, a reminder arrives on the day a card is due, and a webhook adds a card to an end-to-end board.
- **VideoToSlides**: takes a video from a link, tells the person when it is done, and exports to Google Slides.
- **Done when**: all of that works from a phone with every page closed, and a collection that was not ticked stays shut to Claude.

### 7. Everything else

- **Host**: [always-on lambdas](40-calls-and-jobs.md#always-on-lambdas), [collections that only lambdas write](30-data.md#collections-that-only-lambdas-write), the [helper](43-on-your-computer.md#the-helper) for a person’s own computer with the [WebAssembly runner](41-sandbox.md#the-webassembly-runner) it needs, [copies, moves and mirrors](35-copies-and-mirrors.md), and the rest of [everyday management](22-everyday-management.md).
- **Two more small apps**, because the first two need neither of the first two parts: one that watches for something all the time, like FlyoverNotifier, and a card game with hidden hands, like Rook.
- **Done when**: every part of this plan has been used by at least one app.

### 8. Moving the existing apps

One app at a time with the temporary tools, starting with the smallest. Each old app stays up until its replacement is checked, and the tools are removed after the last move.

## Later

- WebAssembly for many functions on the host is a goal, but later. The runner is there from step 7.
