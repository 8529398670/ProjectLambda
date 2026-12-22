# Self-hosted serverless host plan

Updated Dec 22, 2026

The plan is split into parts, in reading order.

| Part | Sections |
| --- | --- |
| [Overview](01-overview.md) | [Goal](01-overview.md#goal) |
| [Functions and repos](02-functions-and-repos.md) | [Functions](02-functions-and-repos.md#functions), [Repos and layout](02-functions-and-repos.md#repos-and-layout) |
| [Routes and UI pages](03-routes-and-pages.md) | [Routes and names](03-routes-and-pages.md#routes-and-names), [Reaching the host](03-routes-and-pages.md#reaching-the-host), [UI pages](03-routes-and-pages.md#ui-pages) |
| [Sign-in and threat model](04-sign-in-and-threats.md) | [Sign-in and session keys](04-sign-in-and-threats.md#sign-in-and-session-keys), [Threat model](04-sign-in-and-threats.md#threat-model) |
| [People and permissions](05-people-and-permissions.md) | [Instances and groups](05-people-and-permissions.md#instances-and-groups), [Roles](05-people-and-permissions.md#roles), [Who can open an app](05-people-and-permissions.md#who-can-open-an-app), [Limits and secrets](05-people-and-permissions.md#limits-and-secrets), [Removing a user](05-people-and-permissions.md#removing-a-user) |
| [Data](06-data.md) | [Collections and queries](06-data.md#collections-and-queries), [Files](06-data.md#files), [Data without versions](06-data.md#data-without-versions), [Size limits](06-data.md#size-limits), [How long things are kept](06-data.md#how-long-things-are-kept) |
| [Encryption](07-encryption.md) | [Data, keys and E2EE](07-encryption.md#data-keys-and-e2ee), [Key libraries](07-encryption.md#key-libraries), [Key hierarchy and instances](07-encryption.md#key-hierarchy-and-instances), [Doc keys in lambda calls](07-encryption.md#doc-keys-in-lambda-calls), [Host escrow (owner setting)](07-encryption.md#host-escrow-owner-setting) |
| [Access and sharing](08-access-and-sharing.md) | [Access modes](08-access-and-sharing.md#access-modes) |
| [Runtimes and updates](09-runtimes-and-updates.md) | [Runtimes and dependencies](09-runtimes-and-updates.md#runtimes-and-dependencies), [Updates](09-runtimes-and-updates.md#updates) |
| [Calls and jobs](10-calls-and-jobs.md) | [Calls](10-calls-and-jobs.md#calls), [Long jobs](10-calls-and-jobs.md#long-jobs), [Schedules and triggers](10-calls-and-jobs.md#schedules-and-triggers), [Always-on lambdas](10-calls-and-jobs.md#always-on-lambdas) |
| [Outside services](11-outside-services.md) | [Incoming webhooks](11-outside-services.md#incoming-webhooks), [Connected accounts](11-outside-services.md#connected-accounts), [Notifications](11-outside-services.md#notifications), [Claude connectors](11-outside-services.md#claude-connectors) |
| [Contract](12-contract.md) | [Interface verbs](12-contract.md#interface-verbs), [Live updates and channels](12-contract.md#live-updates-and-channels), [Calling contract](12-contract.md#calling-contract) |
| [Sandbox](13-sandbox.md) | [Sandbox and network](13-sandbox.md#sandbox-and-network) |
| [Config reference](14-config-reference.md) | [Which file is which](14-config-reference.md#which-file-is-which), [Page](14-config-reference.md#page), [Lambda](14-config-reference.md#lambda), [App](14-config-reference.md#app), [Instance](14-config-reference.md#instance), [Collection](14-config-reference.md#collection), [Host](14-config-reference.md#host), [Set on a screen, not in a file](14-config-reference.md#set-on-a-screen-not-in-a-file) |
| [Features from existing projects](15-existing-features.md) | [Taken from the webserver spec](15-existing-features.md#taken-from-the-webserver-spec), [Taken from ProjectPortal](15-existing-features.md#taken-from-projectportal) |
| [Operations](16-operations.md) | [The host’s screens](16-operations.md#the-hosts-screens), [Local development](16-operations.md#local-development), [Alerts](16-operations.md#alerts), [Removing apps, data and instances](16-operations.md#removing-apps-data-and-instances) |
| [Backups and exports](17-backups-and-exports.md) | [Backups and recovery](17-backups-and-exports.md#backups-and-recovery), [App export and import](17-backups-and-exports.md#app-export-and-import) |
| [Undo and history](19-undo-and-history.md) | [Actions](19-undo-and-history.md#actions), [Undo and redo](19-undo-and-history.md#undo-and-redo), [Back and forward](19-undo-and-history.md#back-and-forward), [History panel](19-undo-and-history.md#history-panel), [Actions by lambdas](19-undo-and-history.md#actions-by-lambdas), [How long it lasts](19-undo-and-history.md#how-long-it-lasts) |
| [Offline and reconnecting](20-offline.md) | [Working offline](20-offline.md#working-offline), [Coming back](20-offline.md#coming-back), [Clashes](20-offline.md#clashes), [What an admin can set](20-offline.md#what-an-admin-can-set), [Privacy and limits](20-offline.md#privacy-and-limits), [How a page opens offline](20-offline.md#how-a-page-opens-offline) |
| [Lambdas on your own computer](21-on-your-computer.md) | [When to use it](21-on-your-computer.md#when-to-use-it), [The helper](21-on-your-computer.md#the-helper), [What it can run](21-on-your-computer.md#what-it-can-run), [Encrypted until it runs](21-on-your-computer.md#encrypted-until-it-runs), [What it can touch](21-on-your-computer.md#what-it-can-touch), [End-to-end docs](21-on-your-computer.md#end-to-end-docs), [What the host does not trust it with](21-on-your-computer.md#what-the-host-does-not-trust-it-with), [What the person does not have to trust](21-on-your-computer.md#what-the-person-does-not-have-to-trust) |
| [Building apps](22-building-apps.md) | [The skill](22-building-apps.md#the-skill), [The check command](22-building-apps.md#the-check-command), [After a push](22-building-apps.md#after-a-push) |
| [Build order and later](18-build-order-and-later.md) | [Build order](18-build-order-and-later.md#build-order), [Later](18-build-order-and-later.md#later) |
