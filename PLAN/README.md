# Self-hosted serverless host plan

Dec 15, 2026

The plan is split into parts, in reading order.

| Part | Sections |
| --- | --- |
| [Overview](01-overview.md) | [Goal](01-overview.md#goal) |
| [Functions and repos](02-functions-and-repos.md) | [Functions](02-functions-and-repos.md#functions), [Repos and layout](02-functions-and-repos.md#repos-and-layout) |
| [Routes and UI pages](03-routes-and-pages.md) | [Routes and names](03-routes-and-pages.md#routes-and-names), [Reaching the host](03-routes-and-pages.md#reaching-the-host), [UI pages](03-routes-and-pages.md#ui-pages) |
| [Sign-in and threat model](04-sign-in-and-threats.md) | [Sign-in and session keys](04-sign-in-and-threats.md#sign-in-and-session-keys), [Threat model](04-sign-in-and-threats.md#threat-model) |
| [Data and encryption](05-data-and-encryption.md) | [Data, keys and E2EE](05-data-and-encryption.md#data-keys-and-e2ee), [Data without versions](05-data-and-encryption.md#data-without-versions) |
| [Runtimes and updates](06-runtimes-and-updates.md) | [Runtimes and dependencies](06-runtimes-and-updates.md#runtimes-and-dependencies), [Updates](06-runtimes-and-updates.md#updates) |
| [Calls and contract](07-calls-and-contract.md) | [Calls](07-calls-and-contract.md#calls), [Interface verbs](07-calls-and-contract.md#interface-verbs), [Calling contract](07-calls-and-contract.md#calling-contract) |
| [Sandbox and limits](08-sandbox-and-limits.md) | [Sandbox and network](08-sandbox-and-limits.md#sandbox-and-network), [Users, limits and secrets](08-sandbox-and-limits.md#users-limits-and-secrets) |
| [Features from existing projects](09-existing-features.md) | [Taken from the webserver spec](09-existing-features.md#taken-from-the-webserver-spec), [Taken from ProjectPortal](09-existing-features.md#taken-from-projectportal) |
| [Operations](10-operations.md) | [Local development](10-operations.md#local-development), [Alerts](10-operations.md#alerts), [Removing apps and users](10-operations.md#removing-apps-and-users), [Backups and recovery](10-operations.md#backups-and-recovery) |
| [Build order and later](11-build-order-and-later.md) | [Build order](11-build-order-and-later.md#build-order), [Later](11-build-order-and-later.md#later) |
