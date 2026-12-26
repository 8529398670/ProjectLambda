# Features from existing projects

## Taken from the webserver spec

The go-webserver template and the webserver-spec skill already give each app these parts. The host gives them once, to every app, so the plan must keep them. It takes what they do, and not their code.

| Area | What the spec has | What the host does with it |
| --- | --- | --- |
| Roles | viewer < user < admin < instance\_admin, plus the owner above all instances | Same roles, one per instance for each person (see [Roles](07-people-and-permissions.md#roles)) |
| Instances | One database per instance, owner seat, per-instance limits and overrides | Groups and data sit inside an instance. Apps are set up once for the host, and each lists the instances that have it (see [Instances and groups](07-people-and-permissions.md#instances-and-groups)) |
| Sign-in | Login links, invite links with a PIN, optional passwords, 2FA (TOTP + recovery codes), guessing limits | One sign-in for every app (see [Inviting people](08-everyday-management.md#inviting-people)) |
| Sessions | Server-side sessions, devices list, revoke one or all others | One sessions screen for every app |
| API keys | `<scope>.<id>.<secret>` keys, role ceiling, rotation, lineage, agent keys (`mint_api_key`), service accounts | Same keys call lambdas; per-page session keys are key-born |
| MCP | `/mcp` JSON-RPC, tools made from the routes | One connector per app, with its lambdas and doc verbs as tools (see [Claude connectors](21-outside-services.md#claude-connectors)) |
| Account data | Copy data between accounts, view links (read-only), mirrors, move an account between instances or servers | Work across every app at once. Mirrors are off until the owner switches them on for a person (see [Copies, moves and mirrors](14-copies-and-mirrors.md)) |
| HTTP | CSRF, rate limits, security headers and CSP, request IDs, error pages, paging and bulk routes | The host does this for every call |
| Files | Chunked encrypted uploads with resume, quota, cleanup, copies, soft delete and restore | Backs the files verbs |
| Data | Soft delete, trash and restore, purge, migrations, sealing at rest, key rotation | Same for docs and lambda state, except that there are no migrations (see [Data without versions](09-data.md#data-without-versions)) |
| Background | Named jobs on a schedule, Jobs screen, signed webhooks with an outbox, activity log with search and redaction | Lambdas’ async jobs and schedules use this |
| Live | Server-sent events, `changes` topics for live screens | Backs watch, pub-sub and presence |
| Ops | Maintenance mode, `/metrics` (Prometheus), health check, scheduled backups, per-instance export and restore, clean stop | One place for every app. Maintenance can be [planned ahead](08-everyday-management.md#announcements-and-planned-maintenance) |
| Config | `config.yaml` + `defaults.yaml`, apply modes, live reload, Settings screen | The same, with every setting and key in the `config.yaml` files on the host. Lambdas and pages keep their own in their repo, without keys |
| Frontend | Themes, `language.yaml` (all strings), shortcuts, undo, asset freshness, live reload, page-event tracking, About and announcement | Given to every UI page by the client library (see [Look, text and shortcuts](04-ui-pages.md#look-text-and-shortcuts)). Undo covers every change and works across devices (see [Undo and history](12-undo-and-history.md)) |
| Docs | `/api/api.json` (OpenAPI), `api.md`, docs pages | Made for each lambda from its describe verb |
| CLI | `manage` commands, control socket, Docker scripts, portable build, demo mode | One CLI for the host |
| Portal | Portal contract v4, service account, capabilities list, conformance tests | Not kept. The host replaces the portal; no contract for outside apps. An app [packed to run by itself](15-backups-and-exports.md#running-an-app-without-the-host) has it if that is chosen when packing |

## Taken from ProjectPortal

The host recreates ProjectPortal; it does not integrate with it. The host is one self-contained main interface that controls everything, and every app opens from it, at the same address or at [its own](03-routes-and-addresses.md#an-apps-own-address). Every app lives inside, so these features work directly: one user record, no per-app keys, no account matching.

No legacy support is built in. The only exception is temporary tools that move existing apps and their data into the host, and those are removed after the moves.

| Area | What ProjectPortal has | What the host does with it |
| --- | --- | --- |
| Apps | An app is a catalog entry: name, address, description, icon, color, listed or hidden, GitHub link, TodoBoard board link | An app points to UI pages and lambdas, with its own slug, all in the app’s `config.yaml`. This is the plane that maps an app’s pages to paths on the host’s address, or on the app’s own. Opening an app signs the person in there, as Open does in ProjectPortal |
| Catalog | Add, edit, delete; health check every 5 minutes and Check now; rotate key | Same screen; health comes from the app’s own lambdas and pages, and there are no per-app keys to rotate |
| My projects | Search, personal tags, star, sort by recent or name, Open, Sign in (fresh login link), Join, Leave, own key, Board and GitHub buttons | The home screen after sign-in. Open needs no new link, because the sign-in is shared |
| Access | Each app is open to all by default; switch a person off per app; admins always allowed | Same default, per instance, and an app can also be limited to chosen groups and people (see [Who can open an app](07-people-and-permissions.md#who-can-open-an-app)) |
| Manage app | Accounts on the app (new, guest view-only for a week, role, expiry, login link), invite links, API keys | Same screen, run directly |
| Groups | A group is an instance; creating one makes it in each chosen app; group admin is `instance_admin` everywhere | A portal group becomes a host instance. Inside an instance, groups are sets of people that share apps and docs. Docs are shared across instances only if the owner [links them](07-people-and-permissions.md#linked-instances), and chosen people can [mirror](14-copies-and-mirrors.md) |
| Moves | Move an app instance, a person or one account between groups, journaled so a restart finishes or rolls back | People move the same way, with the journal (see [Moving a person](14-copies-and-mirrors.md#moving-a-person)). Apps do not need moving, because each lists the instances that have it |
| Directory | Everyone in an instance and their account in each app; refresh hourly; open as someone, set expiry, add an account, see devices and keys | [One page for each person](08-everyday-management.md#a-persons-page); no refresh needed. The owner switches between their own accounts, and nobody opens an app as someone else |
| People | Suggests which app accounts are the same person, with reasons; confirm or Not the same; unplaced and service accounts | Not needed for apps: one user record covers every app. Someone who joined twice can be [merged](14-copies-and-mirrors.md#merging). A temporary tool matches old accounts during the moves |
| Account data | Duplicate a person (with or without data), import data from someone, mirrors, account transfer | Works across all apps at once (see [Copies, moves and mirrors](14-copies-and-mirrors.md)) |
| Theme share | One theme sent to every app the person uses | One theme by default |
| Owner | Owner signs in to each app as its owner (`owner_sign_in`); owner 2FA; control keys per app | The owner is the host’s owner |
| Audit | Audit log of what the portal did, per group | The host’s activity log |
