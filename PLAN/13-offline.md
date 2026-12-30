# Offline and reconnecting

An app keeps working when the connection drops, and catches up by itself when it is back. The shell and the client library do this for every app. A short host update or a tunnel that is down looks the same to a page, so saving does not stop then either.

## Working offline

- **What is saved on the device**: the shell, the files of pages used recently, and the docs those pages read. They are sealed with a key that the browser keeps and does not let scripts copy out. Files attached to docs are saved once they have been opened, if there is room.
- **Opening an app**: one that was used recently opens with no connection and shows the last data it had, with the time it is from.
- **Changing things**: doc changes and uploads go into a waiting list on the device, and the screen shows them at once. A line at the bottom says, for example, “The host cannot be reached. Changes that wait: 3”. The person can open the list and drop any of them. The line is a row of its own below the page, so it covers nothing.
- **Undo** takes a waiting change off the list. Undoing something the host already has waits like any other change. The [History panel](12-undo-and-history.md#history-panel) shows only what is on the device.
- **Queries** run over the saved docs, and the answer says that it may not be complete.
- **Lambdas cannot run**, on the host or on a [linked computer](20-on-your-computer.md), because each run is started by the host. A call fails at once with the code `offline`. A page can mark a call to run later, and it is then sent as a job once the connection is back. A [keyed call](10-encryption.md#doc-keys-in-lambda-calls) is never saved, so it cannot wait.
- **Read only**: [collections that only lambdas write](09-data.md#collections-that-only-lambdas-write), because only the lambda knows the rules.
- **Needs a connection**: sharing, groups, keys and sign-in.
- **Noticing**: the library goes by the host’s heartbeats and its answers, not by what the browser says about the network, which can be wrong.

## Coming back

The library does these in order, with no action from the person:

1. **Check the session.** If it has ended, the waiting changes stay sealed on the device until the same person signs in again. A revoked device is different (see [Privacy and limits](#privacy-and-limits)).
2. **Catch up.** The shell asks for everything that changed after the last change it saw, however long ago that was, and hears which docs went away.
3. **Send the waiting changes**, oldest first. If one is refused, later changes to the same docs wait with it, and the others still go.
4. **Go live.** The bar says that everything is saved, or what needs a decision.

- **Nothing is applied twice.** Each change has an ID of its own, which the host remembers for 90 days once it has saved it. After a lost answer the shell asks, and hears that it is saved. If one was sent, its answer got lost, and the browser comes back only after those 90 days, nobody can tell any more, so the person sees it before it is sent again.
- **One tab sends.** With several tabs open, one does the sending and the others follow it.
- **Not all at once**: after an outage, each device waits a short random time before it returns. Catching up and sending go in batches, so they fit in the person’s request limit.
- **Running jobs**: a job does not stop when its caller goes offline. The page gets the output it missed, up to the last 1 MB, and the result when the job is done. For a keyed job, that output is sealed to the caller and kept only in memory.
- **A call that was waiting for its answer**: it finishes on the host, and the library asks again with the same idempotency key.
- **Not replayed**: who is typing and who is here.

## Clashes

A waiting change carries the doc as it was before. The shell compares the fields that the change names with the doc as it is now, for docs of both modes, and then saves on the condition that nobody was faster.

| What happened meanwhile | Result |
| --- | --- |
| Someone changed other fields | Both stay |
| Both added to a number, or changed a list | Both count |
| Someone changed the same field | `clash` decides: what the page said for this change, or else the collection’s setting |
| Someone deleted the doc, or the person has it no more | They are asked once for each doc: bring it back with their changes, or drop them. If it is still there for others, what they had becomes a new doc of their own |
| The doc was replaced as a whole, or the host does not know the revision it was based on, after a long wait or a restored backup | Counts as a change to every field |
| The person may no longer change the doc | Refused. They can copy out what they wrote |

| `clash` | What happens to the same field |
| --- | --- |
| `ask` (the default) | The saved value stays. The person sees both side by side and picks |
| `last` | The change that arrives last wins |
| `first` | The saved value stays, and the person is told that theirs was not used |

This is about one doc. Between the two sides of a [mirror](14-copies-and-mirrors.md#how-a-mirror-stays-in-step), the last change always wins.

A page can say for one change that the last one wins, such as for the place of a card, and that a change must not wait at all, such as a note that a job is running. The question calls a field what the app calls it in its `language.yaml`, under `fields`.

With the host there, nobody is asked. An app saves a text that people type on the condition that nobody was faster, and otherwise puts both texts together with `host.mergeText`, which leaves out no new word of either.

Whichever value is not used is kept in the history, so it can still be picked later. Changes that need a decision, or that were refused, stay in a line below the bar. It is on every screen of the shell, also for an app that does not open any more. They are not in the notification list, because only this browser knows of them.

## What an admin can set

An app or collection has `offline`, and an instance has `offline.mode`. Each is `edit` (open and change things offline, the default), `read` (open and look) or `off` (nothing is saved on devices). An instance also sets `offline.keep_for`, how long saved data opens without reaching the host, and `offline.max_size`, the most space one device uses for it. A collection sets `clash` (see [Clashes](#clashes)). Their defaults are in the [config reference](24-config-reference.md#instance).

- The strictest one wins, so a collection set to `off` is never saved on a device, whichever app uses it.
- Turning it off deletes what devices have saved, each the next time it reaches the host. Changes already waiting are sent first.
- Past `keep_for`, the saved docs are deleted, but waiting changes never are.
- Over `max_size`, the docs used longest ago go first. If waiting changes alone fill it, the page says that nothing more can be saved, before the person writes more.

## Privacy and limits

- **Signing out** deletes everything saved on the device. If changes are still waiting, the person is asked first.
- **A revoked device or a removed person**: everything saved there is deleted at the next contact with the host, and waiting changes are refused. Until that contact, someone who holds the unlocked device can read what is on it. The time limit relies on the device’s own clock, so it does not stop a determined person.
- **Access that ended**: a doc the person can no longer read is deleted from the device in the same way. A share with an end date is deleted at that date.
- **An app with its own address** saves its docs there, apart from those of the main address, and `offline.max_size` counts for each address. Signing out at the main address ends its sign-in at once, and what it has saved is deleted the next time that address is opened.
- **Shared computers**: “This is a shared computer” at sign-in saves nothing there.
- **View links and send links** save nothing.
- **Safari** can delete saved data, waiting changes included, after 7 days without use (see [Data, keys and E2EE](10-encryption.md#data-keys-and-e2ee)). Apps on the home screen are exempt. The shell asks the browser to keep its data, and suggests the home screen when changes are waiting there.
- **Sending needs the app open** on an iPhone. Other browsers may send in the background, but the host does not count on it.

## How a page opens offline

The shell’s service worker opens the shell itself with no connection. A locked frame has no access to a service worker, so the shell hands the page its saved files:

- It keeps the files of each page as one set, from one version, so a page never mixes old and new files. A new version replaces the set once all of it has arrived.
- It gives the frame the page’s HTML with its styles, pictures and scripts already in place. Scripts that import other scripts get the saved ones.
- The frame stays locked in the same way as online (see [The shell](04-ui-pages.md#the-shell)).
- If a browser cannot open a page this way, pages that are already open there still work offline, and the shell says that a new one needs a connection.
