# People and permissions

The host is for many people, and managing them is built into its main interface, not a separate project portal. Users and sign-in links work as in the go-webserver template.

## Instances and groups

- **Instance**: one set of people with their own walled-off data, such as a lab or a family. Each has its own database and its own key (see [Key hierarchy](10-encryption.md#key-hierarchy-and-instances)).
- **Group**: some of the people inside one instance, who share docs or an app.
- **An app is set up once, for the whole host.** Its pages and lambdas are never copied, and nothing runs until someone uses it. The app’s `config.yaml` lists the instances that have it.
- **Short name**: each instance has one, made from its name, so `Lab` becomes `lab`. Apps list an instance by it, and links use it (see [Page addresses](03-routes-and-addresses.md#page-addresses)). After a rename the old one keeps working and stays reserved.
- **Data stays apart.** In each instance the app has its own docs, files, secrets and schedules. A collection named `cards` in the lab and one named `cards` in the family are two collections. Nothing from one shows up in the other, and no doc can be shared across, unless the owner [links the two](#linked-instances). People the owner has allowed can send each other copies, or keep them in step with a [mirror](14-copies-and-mirrors.md#who-can-use-it). To work with someone from another instance, add them to this one, where their same sign-in works, or send them a view link.
- **Giving an app to an instance**: the host lists the collections that the app’s pages and lambdas name and the instance does not have yet. The owner or an instance admin makes them with one click. It also says when a lambda has to be picked as the one that [writes a collection](09-data.md#collections-that-only-lambdas-write).
- **People in more than one**: a person has one account and signs in once. Only the owner can have [several](#the-owners-own-accounts). The page shows which instance is open, and they can switch. A link says which instance it belongs to, so it always opens in the right one.
- **Name and picture**: each person has one name and one picture for every app, set in My account. The picture is cropped to a square in the browser. Without one, apps show the person’s initials on a color. Looking up a person returns both, but only to people in the same instance, and a view link never shows them.

The owner can move a person or a whole group from one instance to another, and make one of two accounts, sign-ins, groups or instances (see [Moving a person](14-copies-and-mirrors.md#moving-a-person) and [Merging](14-copies-and-mirrors.md#merging)).

### Linked instances

The owner can link two instances, so that their people work together as if they were in one. On each side, a link covers everyone or only chosen groups. It has a tick for each thing it allows:

| Tick | What it allows |
| --- | --- |
| See each other | People and groups of the other side can be found and picked |
| Share | Docs, files and groups can be shared across. Needs the one above |
| Open each other’s apps | People can open the apps of the other side, as a viewer or a user, whichever the owner picks for the link |
| Count as everyone | “Everyone in the instance” means the other side too. Needs Share |

- **Before it is saved**, the owner sees how many people it covers. Count as everyone is off until it is ticked, and the screen says how many docs it would open.
- **A guest place**: a person that the link covers gets an account in the other instance, which belongs to the link. It is an ordinary account in everything else, so roles, limits, [signed lists](steps/5.md#lists-groups-and-sharing) and [removal](#removing-a-user) work as always. Its keys are made the next time that person’s browser is open. A doc shared with them before that waits, as for [someone with no keys yet](11-access-and-sharing.md#signed-device-and-access-lists).
- **Every doc still lives in one instance**, under its keys, its limits and its [overall pick](10-encryption.md#the-overall-pick).
- **One view of both**: where a person can open the app on both sides, the shell asks each side for its docs and joins the answers, as search on Home does. Each doc says which instance it is in. A change goes to the instance of the doc, and a new doc to the one that is open. Without the tick for apps, docs that were shared across open in the app of the person’s own instance, if it has a collection with the same name.
- **Lambdas** run in one instance, which is the one of the docs they are called with. A call that names docs of both gets 400 `two_instances`.
- **Never through a link**: the rights of an admin, secrets, settings, and a third instance. If the lab is linked with the family and the family with a club, the lab and the club still do not know of each other.
- **Someone who is in both already** keeps the account they have, and gets no guest place.
- **Taking a tick away, or ending the link**, counts at once. Guest places pause as on an [end date](08-everyday-management.md#end-dates), and the lists they were in get new keys. Nothing is deleted. Docs that guests own there are listed for the admins under [Needs attention](08-everyday-management.md#needs-attention), and linking again starts everything where it was.
- **Someone who leaves** the instance or the group that the link covers loses the guest place too.
- **Groups inside one instance** need no link: a doc or an app can be shared with several groups.

### The owner’s own accounts

The owner can have as many accounts as they like, to keep things apart, such as work, home and a trial. Each one counts as a person of its own everywhere in this plan, with its own docs, files, role, limits, connected accounts and keys. What they share is the sign-in: the owner signs in once, at the top.

- **Making one**: on the People screen, with a name and an instance. It needs no invite, sign-in or recovery key of its own, because the [owner key](10-encryption.md#the-owner-key) opens it.
- **Switching**: the bar shows which account is open and changes it without signing out. Each tab has its own, and keeps it after a reload. A link never names an account. If only another of the owner’s accounts can open what it points to, the shell switches to that one and says so.
- **Everything in one place**: for the owner, Home, Needs attention, notifications, Jobs and schedules, My sharing and Trash cover all of these accounts together. Each item names its account, and a filter shows just one.
- **Search**: on Home, the owner can search the text fields of the docs in all of them at once. The shell asks each account separately and joins the answers. Opening a result opens the app in the right account and gives the page the doc’s ID.
- **Claude and scripts**: one [connector](21-outside-services.md#one-connector-for-everything) or [API key](#who-can-open-an-app) can cover all of them.
- **Still walled off**: a page, a call or a schedule works in one account at a time, and nothing an app does in one reaches another. The walls are between the accounts, not between them and the owner.
- **Between them**: copies, moves and mirrors need no switch and no agreement, because both sides are the owner’s.
- **Security**: each can have its own [overall pick](10-encryption.md#the-overall-pick), for example Most convenient for one account and Balanced for the rest.
- **Roles**: each has the role it is given in an instance, up to instance admin, so the owner can see an app the way a viewer does. The host’s own screens always act as the owner, whichever account an app is open in.
- **What others see**: one more member, with its own name and picture. Admins also see that it is the owner’s, and cannot change it.

### The test instance

One instance is built in, for the host’s own checks. It has one test user, no real people, and its own docs and secrets.

- **What runs there**: the [health check](19-runtimes-and-updates.md#safe-releases) of every new version, and the check after a [host update](19-runtimes-and-updates.md#updating-the-host). Neither ever touches anyone’s real data.
- **Every app is in it** without being listed, and the collections that its pages and lambdas name are made there by themselves, with the default settings, except that they are host-readable whatever the [overall pick](10-encryption.md#the-overall-pick) is, because the test user has no device. The owner can change those there, for example to list the lambdas that write one.
- **Secrets**: the owner puts test values in its `config.yaml` for the lambdas that need them. A lambda with a secret missing there gets only the start check, and the owner is told.
- **Clearing up**: the host deletes the docs that a check made. Docs that the owner puts there stay, so a sample input can use them.

## Roles

A person has one role in each instance. Each role can do everything the one above it in this table can.

| Role | What it can do |
| --- | --- |
| Viewer | Open apps and read what is shared with them. Changes nothing |
| User | Make, change and share docs. Make groups, and their own API keys, schedules and triggers |
| Admin | Invite people to the instance and remove them from it. Choose who can open each app in the instance. [Help someone who is stuck](08-everyday-management.md#helping-someone-who-is-stuck) |
| Instance admin | Make and manage collections, enter secrets, set the limits and settings of the instance, and see its errors |
| Owner | Everything, in every instance, with one sign-in for [all of their own accounts](#the-owners-own-accounts). Only the owner adds repos, makes and removes instances, removes someone from the whole host, moves people between instances, [links](#linked-instances) and [merges](14-copies-and-mirrors.md#merging) instances, [switches on mirrors](14-copies-and-mirrors.md#who-can-use-it) for a person, sets up apps, gives them their slugs and instances, and changes the host’s `config.yaml` |

**Who can manage whom**: these hold on every screen and in the API.

- An admin or instance admin can manage only people whose role is below their own. That covers changing their role, end date or limits, switching them off for an app, removing them, and [helping them sign in](08-everyday-management.md#helping-someone-who-is-stuck). Only the owner manages instance admins.
- Nobody can give a role above their own, and nobody can be made owner.
- Nobody can change their own role, limits or end date, except that the owner can set their own limits.

**Service accounts**: an instance admin can make an account that is not a person, for a script or another machine. It belongs to one instance, so it stays when whoever made it leaves. It has a role like anyone else, never above its maker’s and never owner. Nobody can sign in as it, and it works only through its API keys. It has no device, so it cannot open end-to-end docs.

No role gives the right to read someone else’s docs. The owner can still read host-readable docs, because the owner holds the host’s keys, and could open the end-to-end docs of anyone with [owner recovery](10-encryption.md#owner-recovery) on (see [Threat model](16-threat-model.md)).

## Who can open an app

- **Everyone in the instance** can open the apps it has, by default.
- **Limiting one**: an admin can limit an app to chosen groups and people, or switch off one person. Switching someone off wins over any group they are in. Admins can always open it. Switching someone off ends their access to that app in that instance at once.
- **Lambdas follow the apps**: a person can call a lambda if it belongs to an app they can open, either because the app lists it or because one of the app’s pages does. A lambda that is in no app can be called only by the owner.
- **Docs are separate**: opening an app does not show anyone’s docs. Each doc’s own sharing decides that (see [Access and sharing](11-access-and-sharing.md#access-modes)).
- **API keys** act for the person who made them, in one instance (see [API keys and scripts](05-contract.md#api-keys-and-scripts)), and stop when that person is removed. A key starts with the rights of a user, or a viewer if its maker is one. Admin or owner rights have to be ticked for that key, and never go past its maker’s own. It can also be limited to chosen lambdas and collections, and the owner can make one that only reads [releases](22-building-apps.md#after-a-push).
- **How long a key lasts**: 90 days by default, and its maker can pick another date or none. They are told 7 days before it ends, and can extend it with one press. Connector keys and [client keys](05-contract.md#clients-outside-the-host) have no end date, because nobody is there to renew them, but stop after 90 days without use.

## Limits and secrets

- Each user has limits (memory, CPU, running lambdas, storage, requests a minute, and calls and jobs waiting). The host’s `config.yaml` sets the defaults. An instance admin can lower them for the instance or for one person, and only the owner can go above the host’s numbers, for an instance, a collection or a person. A lambda’s `config.yaml` can ask for more than it gets by default, but never past the user’s cap.
- **Requests a minute** counts what comes from pages, scripts and connectors, not the calls a lambda makes, so a job that splits into many small calls does not hit it.
- **What counts as storage**: every doc and file a person owns, with its old copies and whatever is in the trash, because all of it takes disk. A change that someone else makes to a doc counts for the doc’s owner. Their account screen shows the total, and they can empty their own trash to free some.
- **Jobs count too**: the saved input and result of a call or job count toward the storage of the person it acts for, for as long as they are kept. For one started through a view link, that is whoever made the link.
- **At the storage limit**, a person cannot make new docs, upload files or start new jobs, and their drop boxes take no more entries (507). Jobs that are already waiting or running still finish and save their result. Changes to docs that already exist still save, so nobody loses work because someone else is full.
- When the machine is full, calls wait in a fair queue per user, then get 429, so one busy app cannot starve the rest. At most 1,000 jobs wait. Whoever has a quarter of those leaves the last quarter to the others, and the owner has 250 places more. A lambda called by another lambda does not wait behind it (see [Calls](17-calls-and-jobs.md#calls)).
- **Secrets** (API keys and the like that one instance’s lambdas need) go in the instance’s `config.yaml`, each with the lambdas that may open it. Each instance has its own (see [Keys and tokens](24-config-reference.md#keys-and-tokens)).
- **Which secrets are needed**: a lambda lists their names, never their values, in its `config.yaml`. The host shows the instance admin which ones are still missing, and the admin puts each value in the instance’s `config.yaml`, with the lambdas that may open it. Listing a name does not give access by itself.
- Logs and output are kept by the host, where the owner can read them (see [How long things are kept](09-data.md#how-long-things-are-kept)). Instance admins see [the errors of their own instance](08-everyday-management.md#errors-for-instance-admins), without the output.

## Removing a user

To stop someone’s access on a set day without removing them, give them an [end date](08-everyday-management.md#end-dates).

A person can be in more than one instance, so there are two ways to remove one:

- **From one instance**: an admin does it, for someone whose [role is below theirs](#roles), and nothing outside that instance changes. Their access to it ends at once: the session, API and connector keys they had for it stop working, their running jobs there stop, and every group they were in there gets a new key (see [Key hierarchy](10-encryption.md#key-hierarchy-and-instances)). They stay signed in, and their devices and other instances are not touched.
- **From the whole host**: only the owner does it. It removes them from every instance and ends their sign-in, sessions and devices. Being removed from the last instance they were in does the same.

Either way, the host then lists everything they own in each of those instances, with the apps that use it, and an admin of that instance decides:

| What they own | What happens |
| --- | --- |
| Docs and files | Passed to another user, or to the trash. An end-to-end doc can only be passed on by a device that can open it, or by the owner’s device when [owner recovery](10-encryption.md#owner-recovery) is on for that person, or by the host with [host escrow](10-encryption.md#host-escrow) on |
| Collections and groups they manage | Management passes to another user, or to the instance admin if nobody is chosen. The docs inside follow the first row |
| Connected accounts | Disconnected, and their tokens and keys deleted |
| Schedules, triggers and always-on lambdas | Paused at once, because they run with that user’s rights. Whoever takes one over turns it back on, and it then runs with their rights |
| API keys | Revoked at once and never passed on. Service accounts belong to the instance, so their keys keep working |
| Linked computers | Running and waiting jobs for that instance stop at once. Removed from the whole host, the helper’s key ends too. A schedule or trigger that ran there needs a computer of whoever takes it over |
| View links and send links they made | Stopped at once |
| Mirrors they are in | Ended. Both sides keep their copies (see [Ending a mirror](14-copies-and-mirrors.md#ending-a-mirror)) |

A user can export their own docs and files at any time, as a readable export (see [App export and import](15-backups-and-exports.md#app-export-and-import)). End-to-end docs are decrypted in their browser.
