# Copies, moves and mirrors

A person’s data can be copied or moved to another account, or kept in step with one. The host does this for every app, so apps need no code for it.

| Choice | What happens |
| --- | --- |
| Copy | A one-time copy. The two are separate afterwards |
| Move | It leaves the old place and arrives in the new one |
| One-way mirror | The copy follows the original, and the person who receives it can only read it |
| Two-way mirror | A change on either side shows up on both |

Two people who only need to work on the same doc share it instead (see [Access and sharing](11-access-and-sharing.md)). A mirror is for when each needs a copy of their own, or when they are in different instances that are not [linked](07-people-and-permissions.md#linked-instances).

## Who can use it

**Mirrors are off by default.** The owner switches them on for one person at a time, on the People screen. A mirror needs the switch on for both people. The same switch lets a person send a copy to someone in another instance. There is no setting that turns it on for a whole instance or for everyone. Between two of the [owner’s own accounts](07-people-and-permissions.md#the-owners-own-accounts) it needs no switch, and nothing has to be accepted.

| What | Who can do it |
| --- | --- |
| Mirror, or send a copy to another instance | Two people who both have the switch on. One offers it and the other accepts. The owner can also offer one between two people, and then both accept |
| Send a copy inside one instance | Any user. The other person accepts it |
| Duplicate a person inside one instance | An admin, and the person agrees if their data is included. The owner needs no agreement |
| Copy one person’s data into another account | An admin inside one instance, or the owner anywhere. The person whose data it is agrees, unless the owner does it |
| Move a person or a group to another instance | The owner |
| [Merge](#merging) two groups of one instance | Someone who manages both |
| Merge anything else | The owner |

- **Why the person has to agree**: no role gives the right to read someone else’s docs, and an admin could otherwise copy them into an account of their own. The owner can already read host-readable docs. Agreeing never opens an end-to-end doc to an admin.
- **What a person can send**: docs and files they own, and the docs of a group they manage, such as a board with all its cards. A mirror of a group includes docs added later. A doc that was only shared with them cannot be sent on this way.
- **Two-way covers both people’s docs.** A two-way mirror of an app’s collections, or of everything, also sends the receiver’s own docs there back to the sender, including ones they already had. Both people see the list before they accept.
- **Switching it off** for a person ends all their mirrors at once. The copies stay.
- **A viewer** can receive a one-way mirror, but cannot be part of a two-way one.
- **Service accounts and the test instance** cannot be used in a copy, move or mirror.

## What goes along

The sender picks one doc or file, a group’s docs, what they own in one app’s collections, or everything they own in the instance. The host first shows what would happen: how much there is, what is left out and why, and which collections are missing. Nothing changes until it is confirmed.

- **Never copied or moved**: sessions, devices, passkeys, passwords, sign-in links, API and connector keys, secrets, connected accounts, view links, send links and linked computers.
- **Sharing does not follow.** A copy belongs to whoever receives it, and only they can see it until they share it. The docs of a group arrive in a new group that the receiver manages.
- **Schedules and triggers** go along only with a whole account. They arrive paused, because they run with the rights of whoever has them.
- **Collections**: each copy goes into the collection with the same name. If the other instance does not have it, the owner or an instance admin makes it with one click first. The receiver must be allowed to add docs there.
- **Collections that only lambdas write**: a mirror or copy never writes into one, because that would skip its rules. Docs from one can go out as a copy or a one-way mirror, if the sender can read them and whoever manages the collection allows it. The receiver picks an ordinary collection for them.
- **Throwaway collections** are left out.
- **Files** go with their docs. Each copy has its own key and its own bytes on the disk, so deleting one never touches the other.
- **Old copies and history** stay behind in a copy or a mirror. A move takes the old copies along.
- **IDs**: a copy gets a new UUID. An ID that someone chose is kept if it is free there, and otherwise the UUID becomes the ID.
- **Links between docs**: where a field holds exactly the UUID of a doc or file that was sent too, the copy gets the new one, so a card still points at its board. The host cannot tell a chosen ID from ordinary text, so it never changes those, and the preview lists the chosen IDs that could not be kept.
- **Storage**: a copy counts toward whoever receives it.

## Duplicating a person

A duplicate is a new account for a different person, with its own sign-in link and its own keys. It can be made with or without the data.

- It gets the same limits, theme and shortcuts, and the same role, but never a role above that of whoever makes it, and never owner. Which groups it joins is ticked one by one.
- With the data, it gets a copy of what the first person owns in that instance.
- End-to-end docs are copied by a device of the first person. Until one has been online, they show as waiting.

## Moving a person

The person keeps their one account and sign-in. What moves is their place in an instance and what they own there. If they are already in the new instance, the two are joined.

- **Docs that only they can see** go along with the same UUID and the same doc keys, which a browser wraps for their new place (see [End-to-end docs](#end-to-end-docs-in-a-move-or-a-merge)). A chosen ID that is taken in the new instance is replaced by the UUID.
- **Docs that others use too**: the owner picks, for each group or doc, whether it moves, or stays with someone else while the person takes a copy. The default is to stay, so a team never loses its board by surprise. The docs of a group can only stay or be copied here, because a whole group is [moved](#moving-a-group) for itself.
- **Everything else** follows [Removing a user](07-people-and-permissions.md#removing-a-user): keys and links stop, connected accounts are disconnected, and groups they leave get a new key. Schedules and triggers move along paused if their lambdas are in an app the new instance has.
- **Role**: the owner picks it for the new instance.
- **Safe to interrupt**: the host writes down each step, and removes nothing from the old instance until everything has arrived. After a restart it finishes the move or puts everything back.

## Moving a group

The owner can move a group to another instance, with its docs and its settings.

- **For each member** the owner picks: move there, be there as well, or leave the group. Being there as well is the default, so nobody loses the rest of what they have. Whoever moves there goes after the group, as in [Moving a person](#moving-a-person).
- **Docs of the group** go along as in [Moving a person](#moving-a-person). Collections that are missing are made with one click first.
- **Docs that the group shares with others** stay where they are, because moving them would take them from people who are not asked. Only what is directly in the group goes. If something stays, the old group stays too, and the preview says how much that is.
- **Apps that were limited to the group** are limited to it in the new instance as well, if they are there.

## Merging

A merge makes two things of the same kind into one. One of them stays, and the name and addresses of the other lead to it. Two accounts of one instance become one without moving anything: the one that stays stands for the other from then on, wherever a doc, a list or a group names it. What is in different instances is moved first.

| Merge | What happens |
| --- | --- |
| Two of the [owner’s own accounts](07-people-and-permissions.md#the-owners-own-accounts) | Docs, files, groups, shares and settings go to the one that stays. If they are in different instances, everything moves there first |
| Two people’s sign-ins, for someone who is there twice | One sign-in stays, with its devices, passkeys and recovery key, and gets the places of the other in every instance. Where both have a place, the two accounts become one. The sessions and devices of the other end |
| Two instances | People, groups, docs, files and apps go over. Collections with the same name become one, with the settings of the one that stays, and each doc keeps its [mode](10-encryption.md#data-keys-and-e2ee). Someone who was in both has one account afterwards. Everybody of the one that goes is a group of their own in the other, so nobody sees more than before. This cannot be taken apart. The empty instance stays until the owner removes it |
| Two groups | Members and docs come together. What others shared with the group that went stays with the people who were in it. Groups of two instances are [moved](#moving-a-group) first |

- **A preview first**, as for every move: what goes over, what is left out and why, and who gets to see what they could not see before.
- **Both people sign it.** Each browser remembers [whose an account is](16-threat-model.md), and refuses another person for it. So the one who gives up an account signs who has it from then on, and browsers go by that and not by what the host says.
- **What clashes is settled there**, with something already picked for each:

| Clash | Picked unless changed |
| --- | --- |
| Two roles in one instance, or two rights in one group | The lower one. If nobody else manages the group, they go on managing it |
| Two limits or end dates | Those of the one that stays |
| The same chosen doc ID twice | The one that stays keeps it, and the other doc gets its UUID as its ID |
| Two secrets with the same name | The one that stays |
| An app that is limited on one side only | It stays limited, to the same people as before |
| Two [overall picks](10-encryption.md#the-overall-pick) | The more private one, for each detail |

- **Safe to interrupt**, as in [Moving a person](#moving-a-person). Until a doc has arrived, it opens in its old place, so people can go on working.
- **What stops**: API and connector keys, view links and send links of the side that goes away. Schedules and triggers arrive paused.
- **History** still says who did what, under the name that the person has now.
- **The owner’s own accounts** cannot be merged into someone else’s, and nobody else’s into them. The [test instance](07-people-and-permissions.md#the-test-instance) and service accounts cannot be merged.

### End-to-end docs in a move or a merge

A doc’s contents stay as they are. Its key is wrapped for one account or list and one collection, and its signature names both and the instance. So in a move, a browser that can open both sides wraps the key again and signs the newest state again, as itself. A merge of two accounts in one instance needs none of that: the browser opens what the other account had with the keys of that one. The history still says who made each change. The browser does so in batches, and goes on where it was after a break.

- **Which browser**: that of the owner for the owner’s own accounts, and for everyone with [owner recovery](10-encryption.md#owner-recovery). For someone without it, that person says yes in a browser of theirs, and for two sign-ins in a browser of each. The last step of a merge of two sign-ins is done by the browser of the one who stays, because it makes their new key. Nobody is asked there if both have owner recovery.
- **For the docs of a group**, that of someone who manages it, or the owner’s as above.
- **Where one thing went** is a signed text, `merged.into`, with the kind, the old UUID, the new one and the number of the text before. The owner key signs it. For two accounts whose person has no owner recovery, both of them sign it too, and for two groups someone who manages both. Devices follow only such a text, so the host cannot make up a merge to give someone more rights. A move has one too, because a device needs it to check the old copies that came along.
- **Old public keys stay**, so every device can still check who made an old change.

### Taking a merge apart

For as long as [`keeping.removed`](24-config-reference.md#host) says, 30 days by default, the owner can take a merge apart. Whoever merged two groups can do that for those.

- What came from the other side goes back to it, with the members, roles and settings it had, also if it was changed since. What was made after the merge stays where it is.
- It has a preview like the merge, which lists the docs that others were given access to since. Those are only theirs again afterwards. Only docs that were changed after the merge have to be sealed and signed again, and docs that are shared are not.
- A sign-in that comes back needs a new link, or a restore link for its end-to-end docs, because its devices are gone.
- Keys and links that stopped do not come back.
- After that time the merge is final, and what was kept for this is deleted. The keys of the account that went stay, because its docs still open with them.

## How a mirror stays in step

- **When**: each saved change is sent on within a few seconds. The host keeps its place, so after a restart nothing is lost and nothing is applied twice. The screen shows when each mirror was last in step.
- **Only the change travels**, not the whole doc. It passes from one instance to the other inside the host, which seals each side with its own instance’s key.
- **No chains**: what arrived through a mirror is never passed on through another, so mirrors cannot loop. To gather several accounts in one place, each gets its own mirror into it. The same doc can be in only one mirror between the same two people.

| What happens | One-way | Two-way |
| --- | --- | --- |
| A new doc is made in what the mirror covers | One made by the sender arrives. The receiver’s own docs stay theirs | One made on either side arrives on the other |
| The original changes | The copy follows | The other side follows |
| The receiver changes a copy | Refused. They can make an ordinary copy and change that | The original follows |
| Different fields change on both sides | Cannot happen | Both stay |
| Numbers and lists change on both sides | Cannot happen | Both count |
| The same field changes on both sides | Cannot happen | The change that reached the host last wins, and the other is kept in the history |
| The original is deleted or restored | The copy goes to the trash or comes back too | The same, from either side |
| The receiver deletes a copy | Only the copy goes, and it is not sent again unless they restore it | The other side goes to the trash too |
| A doc is deleted for good | The other side stays in the trash until its own time is up | The same |

- **Undo** on either side is an ordinary change, so it travels too. Ctrl+Z never undoes something that came in from the other side.
- **History** shows a change from the other side with the name of whoever made it, and says that it came through a mirror. That name is all either side learns about people in the other instance.
- **Triggers** are set off by a mirrored change like by any other, and are told that it was one. The change carries its [depth](17-calls-and-jobs.md#calls) along, so two triggers on either side of a mirror cannot set each other off forever.
- **When the receiver is out of storage**, new docs wait and changes to existing ones still arrive. Both people are told if that lasts an hour.
- **Errors** change nothing. The host tries again, and tells both people if a mirror has been out of step for an hour.

## End-to-end docs

The host cannot read these, so devices do the work.

- The sender’s device seals the doc or the change to the receiver’s public key, after checking the receiver’s signed device list. The receiver’s device opens it and saves it in their own copy, with a new key and its own signature. The two do not have to be online at the same time.
- Until both have been online, the copy shows as waiting. A clash is settled by the device of the side that the doc is from, by the same rules as above.
- No doc key ever leaves its instance.
- A copy takes the mode of the collection it arrives in. If that one is host-readable, the sender is told before anything is sent. It also follows the [host escrow](10-encryption.md#host-escrow) of the place it arrives in.

## Ending a mirror

Either person can end a mirror at any time, and so can the owner. It also ends when one of them is removed, when the owner switches one of them off, or when an instance is removed.

- Both sides keep what they have, as ordinary separate docs that they can change.
- Whoever ends it can put their own copies in the trash in the same step. The sender cannot take back what the receiver already has, and the screen says so before a mirror starts.
- Starting it again is a new offer, which the other person has to accept.

Every copy, move and mirror is in the [activity log](09-data.md#how-long-things-are-kept) of each instance it touches, with who offered it, who accepted and when it ended.

## Between two hosts

Copies and moves work between separate hosts through a file. Mirrors do not, because the two hosts would have to trust and reach each other all the time.

- The file is a [sealed export](15-backups-and-exports.md#app-export-and-import) of one person’s data in one instance, without any code. The person can make one for themselves, and the owner can make one for anyone.
- The owner of the other host imports it into an account there, with the same preview. End-to-end docs open only for the same person, as with any sealed export. The app's own export is for those, because a browser makes it.
- It has nothing private of anybody else: no names, no lists of members and no keys of others. What is in the trash is left out, and a doc whose UUID is there already stays as it is there.
- For a move, the owner removes the person from the old host after checking that everything arrived.
