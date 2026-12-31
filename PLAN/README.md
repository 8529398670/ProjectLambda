# Self-hosted serverless host plan

Updated Dec 31, 2026

The plan is in parts, in reading order. Each part’s files share a first digit, so a new file can join a part without renumbering the rest.

## 1. Basics

What the host is, how apps are laid out, and how pages and lambdas talk to it.

| File | Sections |
| --- | --- |
| [Overview](01-overview.md) | [Goal](01-overview.md#goal) |
| [Functions and repos](02-functions-and-repos.md) | [Functions](02-functions-and-repos.md#functions), [Repos and layout](02-functions-and-repos.md#repos-and-layout) |
| [Routes and addresses](03-routes-and-addresses.md) | [Routes and names](03-routes-and-addresses.md#routes-and-names), [Reaching the host](03-routes-and-addresses.md#reaching-the-host) |
| [UI pages](04-ui-pages.md) | [The shell](04-ui-pages.md#the-shell), [What a page has to do differently](04-ui-pages.md#what-a-page-has-to-do-differently), [What the shell does for a page](04-ui-pages.md#what-the-shell-does-for-a-page), [Look, text and shortcuts](04-ui-pages.md#look-text-and-shortcuts), [Ready-made pieces](04-ui-pages.md#ready-made-pieces), [Accessibility](04-ui-pages.md#accessibility), [Rules for pages](04-ui-pages.md#rules-for-pages) |
| [Contract](05-contract.md) | [Interface verbs](05-contract.md#interface-verbs), [Live updates and channels](05-contract.md#live-updates-and-channels), [Calling contract](05-contract.md#calling-contract) |

## 2. People

Signing in, roles, and the day-to-day work of managing people.

| File | Sections |
| --- | --- |
| [Sign-in](06-sign-in.md) | [Sign-in and session keys](06-sign-in.md#sign-in-and-session-keys), [Sign-in links](06-sign-in.md#sign-in-links), [At an app’s own address](06-sign-in.md#at-an-apps-own-address), [On the home screen](06-sign-in.md#on-the-home-screen) |
| [People and permissions](07-people-and-permissions.md) | [Instances and groups](07-people-and-permissions.md#instances-and-groups), [Linked instances](07-people-and-permissions.md#linked-instances), [Roles](07-people-and-permissions.md#roles), [Who can open an app](07-people-and-permissions.md#who-can-open-an-app), [Limits and secrets](07-people-and-permissions.md#limits-and-secrets), [Removing a user](07-people-and-permissions.md#removing-a-user) |
| [Everyday management](08-everyday-management.md) | [Inviting people](08-everyday-management.md#inviting-people), [The owner’s view of everyone](08-everyday-management.md#the-owners-view-of-everyone), [A person’s page](08-everyday-management.md#a-persons-page), [Getting the owner back in](08-everyday-management.md#getting-the-owner-back-in), [Needs attention](08-everyday-management.md#needs-attention), [Asking for access](08-everyday-management.md#asking-for-access), [Reporting a problem](08-everyday-management.md#reporting-a-problem), [Announcements and planned maintenance](08-everyday-management.md#announcements-and-planned-maintenance), [Many at once](08-everyday-management.md#many-at-once), [App usage](08-everyday-management.md#app-usage) |

## 3. Data and security

Docs and files, encryption, sharing, history, offline, copies, backups, and what it all protects against.

| File | Sections |
| --- | --- |
| [Data](09-data.md) | [Collections and queries](09-data.md#collections-and-queries), [Files](09-data.md#files), [Datasets](09-data.md#datasets), [Data without versions](09-data.md#data-without-versions), [Size limits](09-data.md#size-limits), [How long things are kept](09-data.md#how-long-things-are-kept) |
| [Encryption](10-encryption.md) | [Data, keys and E2EE](10-encryption.md#data-keys-and-e2ee), [The overall pick](10-encryption.md#the-overall-pick), [Key libraries](10-encryption.md#key-libraries), [Key hierarchy and instances](10-encryption.md#key-hierarchy-and-instances), [The sealed connection](10-encryption.md#the-sealed-connection), [Doc keys in lambda calls](10-encryption.md#doc-keys-in-lambda-calls), [Keys that open end-to-end docs](10-encryption.md#keys-that-open-end-to-end-docs), [The owner key](10-encryption.md#the-owner-key) |
| [Access and sharing](11-access-and-sharing.md) | [Access modes](11-access-and-sharing.md#access-modes) |
| [Undo and history](12-undo-and-history.md) | [Actions](12-undo-and-history.md#actions), [Undo and redo](12-undo-and-history.md#undo-and-redo), [Back and forward](12-undo-and-history.md#back-and-forward), [History panel](12-undo-and-history.md#history-panel), [Actions by lambdas](12-undo-and-history.md#actions-by-lambdas), [How long it lasts](12-undo-and-history.md#how-long-it-lasts) |
| [Offline and reconnecting](13-offline.md) | [Working offline](13-offline.md#working-offline), [Coming back](13-offline.md#coming-back), [Clashes](13-offline.md#clashes), [What an admin can set](13-offline.md#what-an-admin-can-set), [Privacy and limits](13-offline.md#privacy-and-limits), [How a page opens offline](13-offline.md#how-a-page-opens-offline) |
| [Copies, moves and mirrors](14-copies-and-mirrors.md) | [Who can use it](14-copies-and-mirrors.md#who-can-use-it), [What goes along](14-copies-and-mirrors.md#what-goes-along), [Duplicating a person](14-copies-and-mirrors.md#duplicating-a-person), [Moving a person](14-copies-and-mirrors.md#moving-a-person), [Moving a group](14-copies-and-mirrors.md#moving-a-group), [Merging](14-copies-and-mirrors.md#merging), [How a mirror stays in step](14-copies-and-mirrors.md#how-a-mirror-stays-in-step), [End-to-end docs](14-copies-and-mirrors.md#end-to-end-docs), [Ending a mirror](14-copies-and-mirrors.md#ending-a-mirror), [Between two hosts](14-copies-and-mirrors.md#between-two-hosts) |
| [Backups and exports](15-backups-and-exports.md) | [Backups and recovery](15-backups-and-exports.md#backups-and-recovery), [App export and import](15-backups-and-exports.md#app-export-and-import), [Running an app without the host](15-backups-and-exports.md#running-an-app-without-the-host) |
| [Threat model](16-threat-model.md) | What end-to-end encryption, the shell and the sandbox do and do not protect against |

## 4. Running code

How lambdas are called, sandboxed, released and updated, where else they run, and how apps are built.

| File | Sections |
| --- | --- |
| [Calls and jobs](17-calls-and-jobs.md) | [Calls](17-calls-and-jobs.md#calls), [Long jobs](17-calls-and-jobs.md#long-jobs), [Schedules and triggers](17-calls-and-jobs.md#schedules-and-triggers), [Always-on lambdas](17-calls-and-jobs.md#always-on-lambdas) |
| [Sandbox](18-sandbox.md) | [Sandbox and network](18-sandbox.md#sandbox-and-network) |
| [Runtimes and updates](19-runtimes-and-updates.md) | [Runtimes and dependencies](19-runtimes-and-updates.md#runtimes-and-dependencies), [Updates](19-runtimes-and-updates.md#updates) |
| [Lambdas on your own computer](20-on-your-computer.md) | [When to use it](20-on-your-computer.md#when-to-use-it), [The helper](20-on-your-computer.md#the-helper), [What it can run](20-on-your-computer.md#what-it-can-run), [Encrypted until it runs](20-on-your-computer.md#encrypted-until-it-runs), [What it can touch](20-on-your-computer.md#what-it-can-touch), [End-to-end docs](20-on-your-computer.md#end-to-end-docs), [What the host does not trust it with](20-on-your-computer.md#what-the-host-does-not-trust-it-with), [What the person does not have to trust](20-on-your-computer.md#what-the-person-does-not-have-to-trust) |
| [Outside services](21-outside-services.md) | [Incoming webhooks](21-outside-services.md#incoming-webhooks), [Public sites](21-outside-services.md#public-sites), [Public endpoints](21-outside-services.md#public-endpoints), [Connected accounts](21-outside-services.md#connected-accounts), [Notifications](21-outside-services.md#notifications), [Claude connectors](21-outside-services.md#claude-connectors) |
| [Building apps](22-building-apps.md) | [Which language](22-building-apps.md#which-language), [One lambda or several](22-building-apps.md#one-lambda-or-several), [The skill](22-building-apps.md#the-skill), [The check command](22-building-apps.md#the-check-command), [After a push](22-building-apps.md#after-a-push), [Local development](22-building-apps.md#local-development) |

## 5. Running the host

Setting it up, its screens, alerts, and removing things.

| File | Sections |
| --- | --- |
| [Operations](23-operations.md) | [Setting up the host](23-operations.md#setting-up-the-host), [The host’s screens](23-operations.md#the-hosts-screens), [Alerts](23-operations.md#alerts), [Slow lambdas](23-operations.md#slow-lambdas), [Removing apps, data and instances](23-operations.md#removing-apps-data-and-instances) |

## 6. Reference

Every setting in one place, and what was carried over from existing projects.

| File | Sections |
| --- | --- |
| [Config reference](24-config-reference.md) | [Which file is which](24-config-reference.md#which-file-is-which), [Page](24-config-reference.md#page), [Lambda](24-config-reference.md#lambda), [App](24-config-reference.md#app), [Instance](24-config-reference.md#instance), [Collection](24-config-reference.md#collection), [Dataset](24-config-reference.md#dataset), [Host](24-config-reference.md#host), [Set on a screen, not in a file](24-config-reference.md#set-on-a-screen-not-in-a-file) |
| [Features from existing projects](25-existing-features.md) | [Taken from the webserver spec](25-existing-features.md#taken-from-the-webserver-spec), [Taken from ProjectPortal](25-existing-features.md#taken-from-projectportal) |

## 7. Build order

| File | Sections |
| --- | --- |
| [Build order and later](26-build-order-and-later.md) | [The two test apps](26-build-order-and-later.md#the-two-test-apps), [How each step goes](26-build-order-and-later.md#how-each-step-goes), [Code style](26-build-order-and-later.md#code-style), [Models and effort](26-build-order-and-later.md#models-and-effort), [Build order](26-build-order-and-later.md#build-order), [Later](26-build-order-and-later.md#later), [Findings](26-build-order-and-later.md#findings) |
| [Step 1: Smallest working host](steps/1.md) | [Scope](steps/1.md#scope), [Code layout](steps/1.md#code-layout), [Wire format](steps/1.md#wire-format), [Sealed bytes](steps/1.md#sealed-bytes), [Pieces in build order](steps/1.md#pieces-in-build-order), [On the EliteDesk and through the tunnel](steps/1.md#on-the-elitedesk-and-through-the-tunnel), [Only the owner can do](steps/1.md#only-the-owner-can-do), [Checklist for done](steps/1.md#checklist-for-done), [Progress](steps/1.md#progress) |
| [Step 2: Private docs](steps/2.md) | [Scope](steps/2.md#scope), [Keys](steps/2.md#keys), [Sealed and signed bytes](steps/2.md#sealed-and-signed-bytes), [Getting in](steps/2.md#getting-in), [The sealed connection](steps/2.md#the-sealed-connection), [End-to-end docs](steps/2.md#end-to-end-docs), [Queries](steps/2.md#queries), [Keyed calls](steps/2.md#keyed-calls), [Pieces in build order](steps/2.md#pieces-in-build-order), [Only the owner can do](steps/2.md#only-the-owner-can-do), [Checklist for done](steps/2.md#checklist-for-done), [Progress](steps/2.md#progress) |
| [Step 3: Real code in sandboxes](steps/3.md) | [Scope](steps/3.md#scope), [Two containers](steps/3.md#two-containers), [The virtual machine](steps/3.md#the-virtual-machine), [Running lambdas](steps/3.md#running-lambdas), [The way out](steps/3.md#the-way-out), [Building images](steps/3.md#building-images), [Repos and releases](steps/3.md#repos-and-releases), [Files](steps/3.md#files), [Jobs and streams](steps/3.md#jobs-and-streams), [Screens and commands](steps/3.md#screens-and-commands), [Settings](steps/3.md#settings), [Pieces in build order](steps/3.md#pieces-in-build-order), [Only the owner can do](steps/3.md#only-the-owner-can-do), [Checklist for done](steps/3.md#checklist-for-done), [Progress](steps/3.md#progress) |
| [Step 4: Safe for real data](steps/4.md) | [Scope](steps/4.md#scope), [Themes and shortcuts](steps/4.md#themes-and-shortcuts), [Ready-made pieces](steps/4.md#ready-made-pieces), [Old copies and the trash](steps/4.md#old-copies-and-the-trash), [Actions and undo](steps/4.md#actions-and-undo), [Backups](steps/4.md#backups), [Restoring](steps/4.md#restoring), [Updates of the host](steps/4.md#updates-of-the-host), [Alerts and getting back in](steps/4.md#alerts-and-getting-back-in), [Export and import](steps/4.md#export-and-import), [Packing an app](steps/4.md#packing-an-app), [Settings](steps/4.md#settings), [Pieces in build order](steps/4.md#pieces-in-build-order), [On the real machines](steps/4.md#on-the-real-machines), [Only the owner can do](steps/4.md#only-the-owner-can-do), [Checklist for done](steps/4.md#checklist-for-done), [Progress](steps/4.md#progress) |
| [Step 5: Other people, and many accounts](steps/5.md) | [Scope](steps/5.md#scope), [Real data](steps/5.md#real-data), [Accounts and instances](steps/5.md#accounts-and-instances), [Keys for everyone](steps/5.md#keys-for-everyone), [Joining and getting back in](steps/5.md#joining-and-getting-back-in), [Signing in more safely](steps/5.md#signing-in-more-safely), [Lists: groups and sharing](steps/5.md#lists-groups-and-sharing), [Links for people with no account](steps/5.md#links-for-people-with-no-account), [Live updates](steps/5.md#live-updates), [Offline](steps/5.md#offline), [The overall pick](steps/5.md#the-overall-pick), [Settings](steps/5.md#settings), [Pieces in build order](steps/5.md#pieces-in-build-order), [On the EliteDesk](steps/5.md#on-the-elitedesk), [Only the owner can do](steps/5.md#only-the-owner-can-do), [Checklist for done](steps/5.md#checklist-for-done), [Progress](steps/5.md#progress) |
| [Step 6: Claude, and work while nobody is there](steps/6.md) | [Scope](steps/6.md#scope), [Keys](steps/6.md#keys), [Keys and end-to-end docs](steps/6.md#keys-and-end-to-end-docs), [Scripts and the command](steps/6.md#scripts-and-the-command), [Claude connectors](steps/6.md#claude-connectors), [Clients outside the host](steps/6.md#clients-outside-the-host), [Notifications](steps/6.md#notifications), [On the home screen](steps/6.md#on-the-home-screen), [Schedules and triggers](steps/6.md#schedules-and-triggers), [Webhooks](steps/6.md#webhooks), [Any public site](steps/6.md#any-public-site), [Connected accounts](steps/6.md#connected-accounts), [Public sites](steps/6.md#public-sites), [Settings](steps/6.md#settings), [Pieces in build order](steps/6.md#pieces-in-build-order), [On the EliteDesk](steps/6.md#on-the-elitedesk), [Only the owner can do](steps/6.md#only-the-owner-can-do), [Checklist for done](steps/6.md#checklist-for-done), [Progress](steps/6.md#progress) |
| [Step 7: Everything else](steps/7.md) | [Scope](steps/7.md#scope), [Managing people](steps/7.md#managing-people), [Everyday management](steps/7.md#everyday-management), [Carrying docs from one place to another](steps/7.md#carrying-docs-from-one-place-to-another), [Merging](steps/7.md#merging), [Linked instances](steps/7.md#linked-instances), [Mirrors](steps/7.md#mirrors), [The WebAssembly runner](steps/7.md#the-webassembly-runner), [Collections that only lambdas write](steps/7.md#collections-that-only-lambdas-write), [What the shell does for a page](steps/7.md#what-the-shell-does-for-a-page), [Always-on lambdas](steps/7.md#always-on-lambdas), [Datasets](steps/7.md#datasets), [Public endpoints](steps/7.md#public-endpoints), [The helper](steps/7.md#the-helper), [Settings](steps/7.md#settings), [Pieces in build order](steps/7.md#pieces-in-build-order), [On the EliteDesk](steps/7.md#on-the-elitedesk), [Only the owner can do](steps/7.md#only-the-owner-can-do), [Checklist for done](steps/7.md#checklist-for-done), [Progress](steps/7.md#progress) |
