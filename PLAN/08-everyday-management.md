# Everyday management

What the owner and the admins do day to day, and how the host makes it quick. Who may do what follows the [roles](07-people-and-permissions.md#roles), and everything here can be done through the API too. Every change is in the activity log, with who made it.

## Inviting people

An admin makes an invite on the People screen, for their own instance.

| | For one person | For a group chat |
| --- | --- | --- |
| Who joins | The person named on it, once | Anyone with the link, until its places run out (1 to 1,000) |
| Role | Any, but never above the role of whoever makes it, and never owner | Viewer or user |
| Lasts | 7 days by default, up to a year | The same |

- **Set in advance**: the role, the groups to join, and an [end date](#end-dates) if there is one. Only groups that the maker may add people to can be picked, because being in a group can show its docs. For an end-to-end group, the person waits until a device of a member who may add people has been online.
- **Sending it**: the host shows the link once, with Copy, Share and a QR code. It sends no email.
- **Someone who already has an account** signs in and joins with it, so nobody ends up with two. The page shows which account it will use, and asks first.
- **Getting back in with a group link**: this works only for someone who joined through that same link and has set a PIN. Everyone else asks an admin for a [new sign-in link](#helping-someone-who-is-stuck), so knowing a name is never enough to take over an account.
- **The list** shows each invite with its maker, its role, who has joined, the places left and when it ends. An invite can be cancelled or given a later end date. Resending makes a new link and stops the old one.
- **It stops by itself** when its maker is removed, or no longer has a role that could make it.

### End dates

A person’s place in an instance can have an end date, for a guest or someone helping for a month. The person and the admins are told 7 days before. On the day, the person’s access to that instance pauses: they cannot open it, and their schedules, triggers, always-on lambdas, API keys, view links and send links there stop. Nothing is deleted or handed over. An admin then picks a later date, which starts all of it again, or [removes the person](07-people-and-permissions.md#removing-a-user).

## The owner’s view of everyone

For the owner, the People screen is one table of all people in all instances, with their instances, roles, groups and last use. It can be searched, and filtered by instance, group, role, app and last use. An admin has the same table for their own instance.

- **Many at once** works on it across instances, with one preview (see [Many at once](#many-at-once)).
- **Add to another instance**: the owner puts someone who already has a sign-in into one more instance, with a role and groups, and no invite. Their keys there are made the next time their browser is open.
- **Move to another group** is one change, so nobody is in both groups, or in neither, on the way. It takes the right to manage both.
- **Rename**: the owner can rename anyone, and an admin those whose role is below theirs. The person is told, and can change it again.
- **From here** the owner also [moves](14-copies-and-mirrors.md#moving-a-person) and [merges](14-copies-and-mirrors.md#merging) people and groups, and [links instances](07-people-and-permissions.md#linked-instances).

## A person’s page

The People screen opens a page for each person, with everything about them in that instance:

- role, groups, end date, and who invited them
- when they were last active, to within 15 minutes
- the apps they can open, and when they last opened each one
- storage used, with trash, old copies and saved jobs counted apart, and their limits
- their devices and API keys, by name and last use
- their schedules, triggers and always-on lambdas
- for the owner only, their [overall pick](10-encryption.md#the-overall-pick) and whether anything was changed by hand

An admin sees only their own instance. The owner sees every instance the person is in, on one page. Nobody sees the contents of the person’s docs there, or their titles.

### Helping someone who is stuck

The same page has a button for each of these:

| Button | What it does |
| --- | --- |
| New sign-in link | Makes a link that works once, within a day |
| Restore their docs | The owner only. Makes a sign-in link that also opens the person’s end-to-end docs on a new device (see [Owner recovery](10-encryption.md#owner-recovery)) |
| Reset 2FA | Turns it off, so the person can set it up again |
| Unlock | Ends the wait after too many wrong codes, passwords or PINs |
| Sign out a device | Ends its sessions, and it deletes what it saved at its next contact |

- **Who can**: an admin for viewers and users, an instance admin for admins too, and the owner for everyone. A sign-in covers every instance, so only the owner can do this for someone who is in more than one. Nobody can do it for themselves here.
- **Never in secret**: the person gets a notification that names who did it and what they did. It stays in their list, and also goes to their devices before any of them is signed out.
- **A plain sign-in link leaves end-to-end docs shut.** Those still take another device, a passkey, the recovery key, or a restore link from the owner. An admin cannot make one. With [host escrow](10-encryption.md#host-escrow) on, any new sign-in link opens them.

### Why can’t they open this?

On a person’s page, an admin picks an app or pastes a link, and the host gives the reason and what would fix it. It uses the same check as a real request, so the two never disagree.

- For an app: the person is not in the instance, the instance does not have the app, the app is limited to groups and people that do not include them, they are switched off for it, or their end date has passed. A button fixes it where the admin has the right to.
- For a doc: it is not shared with them, the share has ended, it is in the trash, or their device has no key for it yet. The answer names the doc’s owner, who can share it, but never its title or contents.
- It answers only about the admin’s own instance. For a link to anything else, it says that there is no such thing in this instance.

## Getting the owner back in

If the owner loses every device, one command on the machine that runs the host makes a new sign-in link. It is the same one that makes the first link on a [new host](23-operations.md#setting-up-the-host):

`host owner-link`

- It prints the link once. The link works once, within 30 minutes. `--reset-2fa` also turns off 2FA, and `--sign-out` ends every other session of the owner’s.
- It works while the host is running or stopped, and there is no page or API for it. Whoever can run commands on that machine can already read the host’s keys, so this gives them nothing new.
- Its use goes in the activity log and sets off an [alert](23-operations.md#alerts).
- Host-readable docs, apps and settings are all there again after signing in. End-to-end docs need the owner’s passkey or recovery key, and either one opens all of the owner’s accounts.
- **If those are lost too**, `host start-over` gives the owner new keys. Apps, settings and host-readable docs stay. The end-to-end docs go to the trash, and come back only if the recovery key turns up within 30 days.

## Needs attention

One screen lists everything that waits for a decision, with a button on each item that fixes it or opens the right place. The bar and the home screen show how many there are. Someone who has nothing to manage never sees it.

| Who | What shows up |
| --- | --- |
| Admins | [Asks for access](#asking-for-access), people whose end date is near or has passed, the things of a removed person that need a new owner, and invites that ran out before everyone joined |
| Instance admins | Those, and missing secrets and collections, a schedule, trigger or always-on lambda that keeps failing, a service key or outgoing webhook that stopped working, people and collections near their storage limit, and [problem reports](#reporting-a-problem) |
| The owner | Those for every instance, people who signed in on a new device and cannot open their docs, and failed or waiting releases, folders that were not imported, names that clash, disk space, backups, and a restore test or a watching machine that is not set up |

- **It keeps itself up to date.** An item appears when the problem does and goes when it is fixed, whoever fixes it.
- **Later**: a person can put an item off for a day or a week. It comes back sooner if it gets worse. This changes only their own list.
- **Alerts** are about the same items, for the ones that cannot wait (see [Alerts](23-operations.md#alerts)).

## Asking for access

The no-access page has a button to ask for access, with room for a short message. The page says that the person’s name is sent along.

- **Who gets it**: for an app, the admins of the instance that the link is for. For a doc in an app the person can already open, the people who can share that doc.
- **Nothing is given away.** The button is always there and always gives the same answer at once, even if there is nothing at that address, and then nobody gets the message. The person hears back only if they are let in, so a refusal does not show that the item exists.
- **Letting them in** is one click: open the app to the person or to one of their groups, share the doc, or [invite](#inviting-people) someone who is not in the instance yet. The person gets a notification with the link.
- **Limits**: one ask a day for each address, and 10 a day for each person. Only someone signed in can ask.

## Reporting a problem

The bar’s menu has “Report a problem”, and so does every error that the shell shows. A page that hides the bar can open the same panel with a verb.

- **What is sent**: the person’s own words, a picture if they add one, and what the shell adds: the app, the address, the versions of the page and its lambdas, the browser, and the codes and request IDs of the last few errors. The person sees all of it before sending. It never includes a doc.
- **Who gets it**: the instance admins and the owner. Either can answer or close it, which counts for both, and the person is told.
- **From report to cause**: a request ID opens the matching line in the errors list. For the owner, it opens the full log.
- A report is kept until it is closed, and then for 30 days.

### Errors for instance admins

Instance admins have an errors list for their own instance: the time, the app, the page or lambda, the error code, the request ID and whose call it was. It does not show what the code printed, because that can hold parts of people’s docs. Only the owner sees that.

## Announcements and planned maintenance

An **announcement** is a line of plain text, up to 500 characters, at the top of every app and host screen. The owner can make one for everyone or for chosen instances, and an instance admin for their own.

- It can have a start and an end, and can also go out as a notification.
- Each person can close it, and it stays closed on all their devices. A changed text shows again.
- Someone using a view link or a send link does not see it.

**Planned maintenance** is set by the owner with a start, an end and one of two modes:

| Mode | What people can do |
| --- | --- |
| Read only | Open and read everything. Changes are refused, and apps that work [offline](13-offline.md) keep them on the device until it ends |
| Closed | Nothing but sign in and see the notice |

- **Before**: an announcement with the times, in each person’s own time zone, goes up as soon as it is planned. Another one appears 15 minutes before the start.
- **At the start**: running jobs and always-on lambdas save their place and stop, as for a [host update](19-runtimes-and-updates.md#updating-the-host). A keyed job gets the same 10 minutes to finish. Schedules wait, and a missed run happens once afterwards.
- **During it**: other calls get 503 with Retry-After. The owner, signed in with a browser, can use everything, to check that it works.
- **At the end**: it ends by itself at the time that was set, so it can never be left on by accident. The owner can end it early or make it longer.
- The owner can also switch it on at once, and still has to give an end.

## Many at once

On the People screen, an admin can tick several people, or everyone that a search or filter finds, and do one thing to all of them: change the role, the end date or the limits, add them to a group, take them out or move them to another one, open or close an app to them, or remove them.

- **The same rules apply** as for one person (see [Roles](07-people-and-permissions.md#roles)): limits need an instance admin, and groups are only those the admin may add people to.
- **A preview first**: it lists who will change, and who will not and why, such as an admin that another admin cannot change.
- It is one [action](12-undo-and-history.md#actions), so it can be undone as a whole, except for the things that [cannot be undone](12-undo-and-history.md#what-cannot-be-undone).

### A new instance from an existing one

When the owner makes an instance, it can start from the settings of another one.

- **Copied**: limits, offline settings, the [overall pick](10-encryption.md#the-overall-pick) with its details, collections with their settings, the groups’ names and settings with nobody in them, which apps it has, and which groups each app is limited to. An app that was limited is never open to everyone in the new one: the groups come along, and one that was limited only to chosen people starts open to admins alone.
- **Never copied**: people, docs, files, secrets, service keys, outgoing webhooks, incoming webhooks, public sites, public endpoints, schedules and triggers. Always-on lambdas start switched off.
- The new instance goes last in each app’s list, so plain links keep opening the one they did.
- The owner sees the whole list and can untick any of it first. Secrets that are still missing then show under [Needs attention](#needs-attention).

## App usage

Each app’s screen shows how much it is used, so the owner can tell what is safe to remove. Instance admins see the same for their own instance.

- **For each instance**: how many people opened it in the last 7, 30 and 90 days, when it was last opened, and how many calls and errors it had.
- **Who**: the people who use it and the day each last opened it. Never what they looked at.
- **Other uses are counted apart**: API keys, Claude connectors, view links, schedules, webhooks and public endpoints. An app that nobody opens can still be busy.
- **Unused pieces**: the owner also sees pages, lambdas and collections that are in no app and had no use for 90 days.
- The daily counts are kept for a year. The test instance is never counted.
