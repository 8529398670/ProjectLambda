# Undo and history

Every change a person makes in any app can be undone and redone, and a History panel shows what happened and when. The host and the client library do this for every app, so a page gets it without code of its own.

## Actions

An **action** is one thing a person did, such as moving a card, however many docs it changed. It holds who did it, when, in which app and view, a short label, and every change it made with the values before and after.

- **Recorded by the host.** Every verb that changes something makes an action, so a page cannot forget to. The one exception is [throwaway data](09-data.md#throwaway-data). An action from an API key or a Claude connector says so.
- **Grouping**: a page can put several changes under one action and give it a label, such as “Moved 5 cards”. Without a label, the library makes one from the verb. Quick repeats of the same change, such as typing or dragging a slider, are joined into one.
- **Lambdas**: changes that a lambda makes during a person’s call join the action that started the call. The action’s ID follows nested calls, like the request ID.
- **Exact values**: an action keeps the old values of only the fields it changed. Undo therefore never depends on old copies of a doc, which join saves made within 5 minutes.
- **End-to-end docs**: the shell makes the old values and the label, seals them with the doc’s key and signs them. The host sees only the IDs, who and when.

## Undo and redo

Undo is a new change that puts the old values back. Nothing is ever erased from the history, and a doc’s revision number still only goes up. Redo reverses an undo. A new action clears the steps that were waiting to be redone.

| The change | What undo does |
| --- | --- |
| Make a doc, upload a file | Moves it to the trash |
| Delete | Restores it |
| Set, replace or remove fields | Puts back the old values, and removes fields that were not there before |
| Add to a number | Subtracts the same amount, so changes by other people still count |
| Add to a list | Takes out the items that were added, and no others equal to them |
| Remove from a list | Puts the items back where they were, or at the end if the list has changed since |
| Share | Takes the share back. It cannot take back what was already read |
| Rename, attach or detach a file | Puts it back as it was |
| Accept a [copy](14-copies-and-mirrors.md) | Moves what arrived to the trash |
| Make, pause or change a schedule or trigger | Puts it back as it was. Runs that already happened stay |

- **All or nothing**: an action that changed several docs is undone as a whole.
- **Someone else changed it since**: if a field the undo would put back has changed since, the host answers 412, changes nothing and lists those fields. The page then offers to undo the rest. Numbers and lists do not clash, as the table shows.
- **Rights**: undo needs the right to make that change now, not only when the action was made.
- **Whose actions**: Ctrl+Z (Cmd+Z on a Mac) undoes the person’s own latest action in that app and instance, from any of their devices. A message says what was undone, and from which device if it was another one. Other people’s actions are only in the [History panel](#history-panel).
- **Redo** is Ctrl+Y or Ctrl+Shift+Z. Both can be changed with the other shortcuts. On a phone, use the [buttons](#back-and-forward).
- **Text fields** keep the browser’s own undo while the cursor is in them.
- **The page shows it by itself**: the shell loads the page again in the same view, unless the page has asked to hear about changes and draws them itself.
- **Changes only on the screen**, such as a filter or a folded panel, are not docs. The page hands the library a way to do each one and a way to undo it, and they join the same order of steps. They last until the tab closes.
- **The host’s screens** work the same way, for settings, apps and collections.

### What cannot be undone

Some things are final. The library knows which ones, so a page can say so and ask before the person acts:

- deleting for good and emptying the trash
- taking away someone’s access, and revoking a key, a link, a device or a session, because undo would quietly trust it again
- signing out
- moving a person to another instance, and [ending a mirror](14-copies-and-mirrors.md#ending-a-mirror)
- a [merge](14-copies-and-mirrors.md#merging), which Ctrl+Z never reaches. The owner can [take it apart](14-copies-and-mirrors.md#taking-a-merge-apart) on a screen of its own for 30 days
- a notification that was sent
- an update of a public site, which has [versions of its own](21-outside-services.md#updating-a-site) to go back to
- anything a lambda did outside the host, unless it has an [undo lambda](#actions-by-lambdas)

## Back and forward

Back and forward move between views. They never change data, and undo never counts a move as a step.

- Every view has its own address (see [Page addresses](03-routes-and-addresses.md#page-addresses)), so the browser’s own buttons work. The library also puts back the scroll position and what was selected.
- **The bar**: the shell shows a small bar with back, forward, undo, redo and History, because an app on the home screen has no browser buttons. A page can hide it and draw its own buttons with the same verbs. The [offline notice](13-offline.md#working-offline) still shows.
- Undoing something that was done in another view goes to that view first, so the person sees what changed.

## History panel

It lists every action on the docs that the person can read, newest first, and can be filtered by person, doc and time. An action that also touched docs they cannot read shows only the part they can.

- **Stepping through**: the person can step back and forward through the actions and see the app as it was at each one. The page draws its normal screen, the host answers its reads as of that moment, and nothing can be changed until the person leaves.
- **Today’s permissions apply**: an old moment never shows a doc that the person cannot read now. Docs deleted for good are missing from it.
- **Go back to this point**: the host first shows what would change. It covers the person’s own actions in that app unless they pick everyone’s, and it changes only docs they may change. Fields that clash are listed and left alone. Going back is one action, so it can be undone too. One past the [batch limit](09-data.md#size-limits) is saved in several batches, and goes on where it was if it breaks off.
- **End-to-end docs**: the shell works out the earlier state in the browser.
- **View links** show no history.

## Actions by lambdas

The host undoes doc changes by itself, without running the lambda again. Two cases need more, and for them a lambda can name another lambda under `undo` in its `config.yaml`:

- It writes a [collection that only lambdas write](09-data.md#collections-that-only-lambdas-write), where the rules decide whether a step back is allowed. The undo lambda has to be one that the collection lists too.
- It did something outside the host, such as adding a calendar event.

The host runs the undo lambda with the action, the original input and result if they are still kept, and the direction, `undo` or `redo`. It acts for the person who asks, and undoes the whole action, docs included. If it refuses or fails, the action stays as it is and the person is told. Without an undo lambda, such an action is marked as one that cannot be undone. A keyed call’s input is never saved, so its undo lambda gets only the action.

- **Triggers** run after an undo as after any change, and are told that it was one. Changes that a trigger made are listed under the action that set it off, and are undone separately.
- **Schedules and webhooks** make actions as well. They show in the panel under the person they act for, but Ctrl+Z never reaches them.

## How long it lasts

Actions are kept for 30 days, and a collection can change that with `keep_undo`. They count toward the storage of each doc’s owner. When a doc is deleted for good, its part of every action goes with it. Older states still come back through the doc’s [old copies](09-data.md#how-long-things-are-kept).
