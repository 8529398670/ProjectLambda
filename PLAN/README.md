# Self-hosted serverless host plan

Updated Dec 22, 2026

The plan is in parts, in reading order. Each part’s files share a first digit, so a new file can join a part without renumbering the rest.

## 1. Basics

What the host is, how apps are laid out, and how pages and lambdas talk to it.

| File | Sections |
| --- | --- |
| [Overview](10-overview.md) | [Goal](10-overview.md#goal) |
| [Functions and repos](11-functions-and-repos.md) | [Functions](11-functions-and-repos.md#functions), [Repos and layout](11-functions-and-repos.md#repos-and-layout) |
| [Routes and addresses](12-routes-and-addresses.md) | [Routes and names](12-routes-and-addresses.md#routes-and-names), [Reaching the host](12-routes-and-addresses.md#reaching-the-host) |
| [UI pages](13-ui-pages.md) | [The shell](13-ui-pages.md#the-shell), [What a page has to do differently](13-ui-pages.md#what-a-page-has-to-do-differently), [What the shell does for a page](13-ui-pages.md#what-the-shell-does-for-a-page), [Look, text and shortcuts](13-ui-pages.md#look-text-and-shortcuts), [Rules for pages](13-ui-pages.md#rules-for-pages) |
| [Contract](14-contract.md) | [Interface verbs](14-contract.md#interface-verbs), [Live updates and channels](14-contract.md#live-updates-and-channels), [Calling contract](14-contract.md#calling-contract) |

## 2. People

Signing in, roles, and the day-to-day work of managing people.

| File | Sections |
| --- | --- |
| [Sign-in](20-sign-in.md) | [Sign-in and session keys](20-sign-in.md#sign-in-and-session-keys), [Sign-in links](20-sign-in.md#sign-in-links), [On the home screen](20-sign-in.md#on-the-home-screen) |
| [People and permissions](21-people-and-permissions.md) | [Instances and groups](21-people-and-permissions.md#instances-and-groups), [Roles](21-people-and-permissions.md#roles), [Who can open an app](21-people-and-permissions.md#who-can-open-an-app), [Limits and secrets](21-people-and-permissions.md#limits-and-secrets), [Removing a user](21-people-and-permissions.md#removing-a-user) |
| [Everyday management](22-everyday-management.md) | [Inviting people](22-everyday-management.md#inviting-people), [A person’s page](22-everyday-management.md#a-persons-page), [Getting the owner back in](22-everyday-management.md#getting-the-owner-back-in), [Needs attention](22-everyday-management.md#needs-attention), [Asking for access](22-everyday-management.md#asking-for-access), [Reporting a problem](22-everyday-management.md#reporting-a-problem), [Announcements and planned maintenance](22-everyday-management.md#announcements-and-planned-maintenance), [Many at once](22-everyday-management.md#many-at-once), [App usage](22-everyday-management.md#app-usage) |

## 3. Data and security

Docs and files, encryption, sharing, history, offline, copies, backups, and what it all protects against.

| File | Sections |
| --- | --- |
| [Data](30-data.md) | [Collections and queries](30-data.md#collections-and-queries), [Files](30-data.md#files), [Data without versions](30-data.md#data-without-versions), [Size limits](30-data.md#size-limits), [How long things are kept](30-data.md#how-long-things-are-kept) |
| [Encryption](31-encryption.md) | [Data, keys and E2EE](31-encryption.md#data-keys-and-e2ee), [The overall pick](31-encryption.md#the-overall-pick), [Key libraries](31-encryption.md#key-libraries), [Key hierarchy and instances](31-encryption.md#key-hierarchy-and-instances), [The sealed connection](31-encryption.md#the-sealed-connection), [Doc keys in lambda calls](31-encryption.md#doc-keys-in-lambda-calls), [Keys that open end-to-end docs](31-encryption.md#keys-that-open-end-to-end-docs), [The owner key](31-encryption.md#the-owner-key) |
| [Access and sharing](32-access-and-sharing.md) | [Access modes](32-access-and-sharing.md#access-modes) |
| [Undo and history](33-undo-and-history.md) | [Actions](33-undo-and-history.md#actions), [Undo and redo](33-undo-and-history.md#undo-and-redo), [Back and forward](33-undo-and-history.md#back-and-forward), [History panel](33-undo-and-history.md#history-panel), [Actions by lambdas](33-undo-and-history.md#actions-by-lambdas), [How long it lasts](33-undo-and-history.md#how-long-it-lasts) |
| [Offline and reconnecting](34-offline.md) | [Working offline](34-offline.md#working-offline), [Coming back](34-offline.md#coming-back), [Clashes](34-offline.md#clashes), [What an admin can set](34-offline.md#what-an-admin-can-set), [Privacy and limits](34-offline.md#privacy-and-limits), [How a page opens offline](34-offline.md#how-a-page-opens-offline) |
| [Copies, moves and mirrors](35-copies-and-mirrors.md) | [Who can use it](35-copies-and-mirrors.md#who-can-use-it), [What goes along](35-copies-and-mirrors.md#what-goes-along), [Duplicating a person](35-copies-and-mirrors.md#duplicating-a-person), [Moving a person](35-copies-and-mirrors.md#moving-a-person), [How a mirror stays in step](35-copies-and-mirrors.md#how-a-mirror-stays-in-step), [End-to-end docs](35-copies-and-mirrors.md#end-to-end-docs), [Ending a mirror](35-copies-and-mirrors.md#ending-a-mirror), [Between two hosts](35-copies-and-mirrors.md#between-two-hosts) |
| [Backups and exports](36-backups-and-exports.md) | [Backups and recovery](36-backups-and-exports.md#backups-and-recovery), [App export and import](36-backups-and-exports.md#app-export-and-import) |
| [Threat model](37-threat-model.md) | What end-to-end encryption, the shell and the sandbox do and do not protect against |

## 4. Running code

How lambdas are called, sandboxed, released and updated, where else they run, and how apps are built.

| File | Sections |
| --- | --- |
| [Calls and jobs](40-calls-and-jobs.md) | [Calls](40-calls-and-jobs.md#calls), [Long jobs](40-calls-and-jobs.md#long-jobs), [Schedules and triggers](40-calls-and-jobs.md#schedules-and-triggers), [Always-on lambdas](40-calls-and-jobs.md#always-on-lambdas) |
| [Sandbox](41-sandbox.md) | [Sandbox and network](41-sandbox.md#sandbox-and-network) |
| [Runtimes and updates](42-runtimes-and-updates.md) | [Runtimes and dependencies](42-runtimes-and-updates.md#runtimes-and-dependencies), [Updates](42-runtimes-and-updates.md#updates) |
| [Lambdas on your own computer](43-on-your-computer.md) | [When to use it](43-on-your-computer.md#when-to-use-it), [The helper](43-on-your-computer.md#the-helper), [What it can run](43-on-your-computer.md#what-it-can-run), [Encrypted until it runs](43-on-your-computer.md#encrypted-until-it-runs), [What it can touch](43-on-your-computer.md#what-it-can-touch), [End-to-end docs](43-on-your-computer.md#end-to-end-docs), [What the host does not trust it with](43-on-your-computer.md#what-the-host-does-not-trust-it-with), [What the person does not have to trust](43-on-your-computer.md#what-the-person-does-not-have-to-trust) |
| [Outside services](44-outside-services.md) | [Incoming webhooks](44-outside-services.md#incoming-webhooks), [Connected accounts](44-outside-services.md#connected-accounts), [Notifications](44-outside-services.md#notifications), [Claude connectors](44-outside-services.md#claude-connectors) |
| [Building apps](45-building-apps.md) | [The skill](45-building-apps.md#the-skill), [The check command](45-building-apps.md#the-check-command), [After a push](45-building-apps.md#after-a-push), [Local development](45-building-apps.md#local-development) |

## 5. Running the host

Setting it up, its screens, alerts, and removing things.

| File | Sections |
| --- | --- |
| [Operations](50-operations.md) | [Setting up the host](50-operations.md#setting-up-the-host), [The host’s screens](50-operations.md#the-hosts-screens), [Alerts](50-operations.md#alerts), [Removing apps, data and instances](50-operations.md#removing-apps-data-and-instances) |

## 6. Reference

Every setting in one place, and what was carried over from existing projects.

| File | Sections |
| --- | --- |
| [Config reference](60-config-reference.md) | [Which file is which](60-config-reference.md#which-file-is-which), [Page](60-config-reference.md#page), [Lambda](60-config-reference.md#lambda), [App](60-config-reference.md#app), [Instance](60-config-reference.md#instance), [Collection](60-config-reference.md#collection), [Host](60-config-reference.md#host), [Set on a screen, not in a file](60-config-reference.md#set-on-a-screen-not-in-a-file) |
| [Features from existing projects](61-existing-features.md) | [Taken from the webserver spec](61-existing-features.md#taken-from-the-webserver-spec), [Taken from ProjectPortal](61-existing-features.md#taken-from-projectportal) |

## 9. Build order

| File | Sections |
| --- | --- |
| [Build order and later](90-build-order-and-later.md) | [The two test apps](90-build-order-and-later.md#the-two-test-apps), [How each step goes](90-build-order-and-later.md#how-each-step-goes), [Models and effort](90-build-order-and-later.md#models-and-effort), [Build order](90-build-order-and-later.md#build-order), [Later](90-build-order-and-later.md#later) |
