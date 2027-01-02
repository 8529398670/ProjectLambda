# Config reference

Every setting in one place. The other parts explain why each one exists.

## Which file is which

| File | Where it lives | Who changes it |
| --- | --- | --- |
| A page’s or lambda’s `config.yaml` | In its folder in the repo | Whoever edits the repo |
| A repo’s `config.yaml` | At the top of the repo. It sets defaults for every page and lambda in it, with the same keys | Whoever edits the repo |
| An app’s `config.yaml` | On the host | The owner |
| An instance’s `config.yaml` | On the host | The owner and its instance admins |
| A collection’s `config.yaml` | On the host | The owner, or someone who manages the collection |
| A dataset’s `config.yaml` | On the host | The owner, or an instance admin for one of their instance |
| The host’s `config.yaml` | On the host | The owner |

- Every key is optional unless the table says otherwise.
- A key the host does not know gives a warning and is ignored. A wrong value stops only that one page, lambda, app or collection from being saved or released, and the host says which line it is on.

### Keys and tokens

Every key, token and password that the owner or an instance admin enters goes in a `config.yaml` on the host, like any other setting. There is no separate file for secrets.

| What | Which file |
| --- | --- |
| A key for the whole host or for every app, such as Hugging Face, Pushover, a Git access token, or the client ID and secret for Google sign-in | The host’s |
| A key for one instance only | That instance’s |

- **Not in a repo**: the `config.yaml` of a page, lambda or repo is committed to Git, so it holds only the names of the keys it needs.
- **Reading them**: the files are plain text that only the host’s own account on the machine can read. A lambda never sees the file. It asks for a key by name, and the host gives it only the ones it may use.
- **On the screens**, which edit the same files, a value shows as dots until someone who may change it asks to see it. The API can set a value but never returns one, and no value goes in a log.
- **Kept by the host itself**, because nobody types them into a setting: the keys the host makes, each person’s own keys and passwords, and the tokens that come back when a person connects an account.

## Page

```yaml
lambdas:
  - lambdas/add-card             # in this repo
  - tools/lambdas/send-report    # in another repo
collections:
  cards: write                   # read, or write (which includes reading)
  reports: read
allowed_hosts: [tiles.example.com]
```

| Key | What it sets | Default |
| --- | --- | --- |
| `lambdas` | The lambdas the page can call | None |
| `collections` | The collections it uses itself, each `read` or `write`. What its lambdas use is in their own files | None |
| `shared` | The [shared folders](02-functions-and-repos.md#shared-code) it uses | None |
| `allowed_hosts` | The other sites it may load images, media, fonts and styles from, and send requests to, written as for a [lambda](#lambda), but never `any` | None |
| `guide` | A text file beside it, of at most 8 KB, that tells [Claude](21-outside-services.md#claude-connectors) what its collections hold and how to use them | None |
| `browser` | The browser features it may ask the person for, such as `camera`, `microphone`, `location` (once), `follow_location`, `keep_awake` and `clipboard` | None |
| `wasm` | Whether it may run WebAssembly | `false` |
| `alias` | Another name in the same repo, such as `pages/new` | The folder path |
| `pin` | A commit to stay on | The latest commit |
| `keep_logs` | How long its error reports are kept | 30 days |

## Lambda

```yaml
run: warm
timeout: 30s
collections: {cards: write}
allowed_hosts: [api.example.com]
secrets: [example_api_key]
health: {title: "Test card"}
```

| Key | What it sets | Default |
| --- | --- | --- |
| `alias` | Another name in the same repo, such as `lambdas/new` | The folder path |
| `run` | `fresh`: a new sandbox for each call. `warm`: kept between calls from the same user who came in the same way (see [Calls](17-calls-and-jobs.md#calls)). `always`: stays running, one copy per instance (see [Always-on lambdas](17-calls-and-jobs.md#always-on-lambdas)) | `fresh` |
| `jobs_only` | Always gives back a job ID, even to a `call` | `false` |
| `undo` | The lambda that undoes and redoes what this one did (see [Actions by lambdas](12-undo-and-history.md#actions-by-lambdas)) | None, so the host undoes only its doc changes |
| `timeout` | The longest a waiting call may take | 100 seconds, which is also the most |
| `max_run` | The longest a job may take | 15 minutes, up to the owner’s cap |
| `retries` | How many times to try again after a failure | 0 |
| `lambdas` | The lambdas it calls | None |
| `collections` | The collections it uses, each `read` or `write` (see [Calls](17-calls-and-jobs.md#calls)) | None, so only those its caller can reach |
| `shared` | The [shared folders](02-functions-and-repos.md#shared-code) it uses | None |
| `datasets` | The [datasets](09-data.md#datasets) it reads, by name, such as `[roads]` | None |
| `accounts` | The connected services it uses, and the access it needs from each, or `key` for a [service that uses a key](21-outside-services.md#services-that-use-a-key) | None |
| `allowed_hosts` | The outside hosts it may reach, such as `api.example.com`, `*.example.com` for all below it, or `example.com:8443`. `any` in place of the list is [any public site](18-sandbox.md#any-public-site), for a lambda that lists no `collections`, `datasets`, `secrets`, `accounts` or `lambdas` | None |
| `secrets` | The names of the secrets it needs, never the values | None |
| `memory`, `cpu` | What its sandbox gets. `cpu` is a whole number | The owner’s default, up to the user’s cap. 64 MB for a `main.wasm` or `main.js`, which always has one processor and 4 GB at most |
| `scratch` | The size of its temporary disk, at `/scratch`. Not for a `main.wasm` or `main.js` | No disk |
| `ready` | `auto`, `always` (at least one) or `never` keep a sandbox ready | `auto` |
| `runs_on` | `host`, or `computer` for the person’s own (see [Lambdas on your own computer](20-on-your-computer.md)). `computer` needs a `main.wasm` or `main.js`, and cannot be used with `secrets` | `host` |
| `computer` | With `runs_on: computer`, what it asks the person for: `folders` (each `read` or `write`), `addresses` and `print` | Nothing |
| `wait_for_computer` | How long a job waits for a computer that is off | 7 days |
| `input`, `output` | What it takes and returns, as JSON Schema (version 2020-12) | None, so nothing is checked |
| `health` | A sample input that is safe to run at any time | None, so only the start is checked |
| `pin` | A commit to stay on | The latest commit |
| `rebuild` | Whether its image is rebuilt on the host’s timer | `true` |
| `keep_logs` | How long logs and output are kept | 30 days |
| `keep_results` | How long job results are kept | 7 days |

## App

An example is in [Setting up an app](02-functions-and-repos.md#setting-up-an-app).

| Key | What it sets | Default |
| --- | --- | --- |
| `name` | The app’s name. Required | |
| `pages` | Which page is on which path. At least one is required | |
| `slug` | Its place in the host’s address, such as `/todo` (see [One address](03-routes-and-addresses.md#one-address)) | Made from the name |
| `address` | An address of its own, such as `https://todo.example.org`, already added in Cloudflare (see [An app’s own address](03-routes-and-addresses.md#an-apps-own-address)). Changing it ends the sign-ins at the old one | None, so the app opens at its slug |
| `instances` | Who has the app, by short name. Plain links open the first one (see [Page addresses](03-routes-and-addresses.md#page-addresses)) | None |
| `lambdas` | Lambdas to show with the app and offer on its Claude connector | Only those its pages list |
| `icon`, `color`, `description` | How it looks on the home screen | Plain |
| `listed` | Whether it shows on the home screen | `true` |
| `offline` | `edit`, `read` or `off` (see [What an admin can set](13-offline.md#what-an-admin-can-set)) | `edit`. The strictest of the app, instance and collection wins |
| `links` | Other links to show with it, such as its repo or its board | None |
| `clients` | Its [clients outside the host](05-contract.md#clients-outside-the-host), by name. Each has its `origins`, and its `lambdas` and `collections` as for a [page](#page) | None |
| `sites` | Its [public sites](21-outside-services.md#public-sites), by name. Each has an `address`, an `instance`, the `published_by` lambdas, `allowed_hosts` as for a [page](#page), and `framed_by`, the sites that may show it inside their own pages | None |
| `endpoints` | Its [public endpoints](21-outside-services.md#public-endpoints), by name. Each has the `site` whose address it is at, its `path`, `methods`, `lambda`, `instance`, `collections`, `add_to` for end-to-end collections, `secrets`, `datasets`, the `query` fields that count, and `keep_answer` | None |

An app with a site and one endpoint:

```yaml
name: Journal
instances: [family]
pages: {/: tools/pages/journal}
sites:
  main:
    address: https://journal.example.org
    instance: family
    published_by: [tools/lambdas/publish]
endpoints:
  comment:
    site: main
    path: /_live/comment
    methods: [POST]
    lambda: tools/lambdas/comment
    instance: family
    collections: {comments: write}
```

An app with a browser extension:

```yaml
clients:
  extension:
    origins: ["chrome-extension://abcdefghijklmnopabcdefghijklmnop", moz-extension]
    collections: {cards: write}
```

`sites` and `endpoints` are changed only on the screen, signed in. A save by API that changes either is refused.

Who in an instance can open the app is not in this file. An admin sets it on the host’s screen, for their own instance.

## Instance

```yaml
name: Lab
limits: {memory: 2GB, running: 10, storage: 2GB}
secrets:
  shop_signing_key:
    value: "..."
    lambdas: [tools/lambdas/mark-paid]
service_keys:
  hugging_face: "..."
```

| Key | What it sets | Default |
| --- | --- | --- |
| `name` | Its name, which is unique on the host. Required | |
| `short_name` | What apps list it by and links use | Made from the name |
| `limits.memory` | The memory one person’s lambdas use together. Only the owner can set this or any other limit above the host’s | The host’s |
| `limits.running` | How many lambdas one person can have running | The host’s |
| `limits.storage` | How much one person can store, with old copies, trash and saved jobs | The host’s |
| `limits.cpu` | The CPU one person’s lambdas use together | The host’s |
| `limits.requests` | How many requests a minute one person can make from pages, scripts and connectors | The host’s |
| `limits.queue` | How many calls and jobs one person can have waiting | The host’s |
| `webhooks` | The outgoing webhooks a callback can use, each with a name and an HTTPS address. The host keeps their signing secrets | None |
| `hooks` | The [incoming webhooks](21-outside-services.md#incoming-webhooks) of the owner, each with a name. `lambda`, `account`, `app` and `collections` say what runs, for whom and what it reaches, `waits` whether its answer is passed on, `per_minute` and `size` the limits, and `off` turns it off. The host keeps their addresses | None; 120 a minute, 1 MB |
| `offline.mode` | `edit`, `read` or `off`, for every app in the instance | `edit` |
| `offline.keep_for` | How long data saved on a device opens without reaching the host | 7 days |
| `offline.max_size` | The most space one device uses for the instance | 500 MB |
| `secrets` | The values of the [secrets](07-people-and-permissions.md#limits-and-secrets) its lambdas need. Each has a `value` and the `lambdas` that may open it | None |
| `service_keys` | The instance’s own keys for [services that use a key](21-outside-services.md#services-that-use-a-key), by the name of the service. Each is the key, or a map with its fields and `a_day` | None, so the host’s are used |
| `encryption.level` and its four details | As for the host, for this instance only. Only the owner sees and changes them (see [The overall pick](10-encryption.md#the-overall-pick)) | The host’s |

## Collection

```yaml
name: cards
new_docs: {seen_by: group, encryption: host-readable}
indexes:
  filter: [done, due]
  text: [title]
```

One that only a lambda writes:

```yaml
name: games
new_docs: {seen_by: nobody}
written_by: [tools/lambdas/play-turn]
```

| Key | What it sets | Default |
| --- | --- | --- |
| `name` | Its name, which is unique in the instance. Required | |
| `written_by` | The only lambdas that can change docs here. People can then only read (see [Collections that only lambdas write](09-data.md#collections-that-only-lambdas-write)) | None, so people change docs as each one is shared |
| `new_docs.seen_by` | `maker`, `group` or `everyone`. With `written_by`, `maker` is whoever started the call, and `nobody` is allowed too | `maker` |
| `new_docs.others_can` | What people other than the maker can do with a new doc: `read`, `add` (to its lists) or `change` (which includes deleting). Not used with `written_by` | With `group`, what the group lets each member do. With `everyone`, `read` |
| `new_docs.group` | With `group`, the one used when a new doc names none | None, so the doc has to name one |
| `new_docs.encryption` | `end-to-end` or `host-readable` (see [Which mode to pick](10-encryption.md#which-mode-to-pick)). With `written_by`, always `host-readable`. Where the [overall pick](10-encryption.md#the-overall-pick) lets the host open nothing, only `end-to-end` | `end-to-end` |
| `can_add` | The roles or groups that can add docs. Not used with `written_by` | Everyone except viewers |
| `indexes.filter`, `indexes.text` | The fields to keep ready for filters and sorting, and for text search. A field inside another is named by its [path](09-data.md#data-without-versions) | None |
| `storage` | With `written_by`, how much the collection can store. Only the owner can set more than the default | The host’s limit for one person |
| `join_saves` | How long one person’s saves of the same doc count as one old copy. `0` keeps every save | 5 minutes |
| `keep_copies` | How long old copies of docs are kept | All for 30 days, then one a day for a year |
| `keep_undo` | How long actions can be undone and seen in the history | 30 days |
| `keep_trash` | How long the trash is kept | 30 days |
| `delete_after` | How long after its last save a doc is deleted (see [Throwaway data](09-data.md#throwaway-data)) | Never |
| `throwaway` | Keeps no old copies, actions, trash or backups of the docs. Needs `delete_after` | `false` |
| `name_field` | The field that names a doc in the trash and the history | `title`, `name` or `text`, or else the first text in it |
| `offline` | `edit`, `read` or `off`. With `written_by`, `edit` counts as `read` | `edit`, or `off` with `throwaway` |
| `clash` | What happens when an offline change meets a newer value in the same field: `ask`, `last` or `first` (see [Clashes](13-offline.md#clashes)) | `ask` |

## Dataset

```yaml
name: roads
size: 6GB
built_by: tools/lambdas/build-roads
public: true
```

| Key | What it sets | Default |
| --- | --- | --- |
| `name` | Its name, which is unique in the instance, or among the ones that every instance shares. Required | |
| `size` | The most it can hold, up to 100 GB. Above 5 GB only the owner can set it. Required | |
| `built_by` | The only lambda that can build it. Required | |
| `public` | Whether it is made only from public data (see [Datasets](09-data.md#datasets)) | `false` |

## Host

The names of the keys are settled in the plan of the step that builds them, starting with [step 1](steps/1.md#the-hosts-configyaml).

```yaml
repos:
  tools:
    address: https://github.com/example/tools.git
    token: "..."
services:
  hugging_face:
    name: Hugging Face
    hosts: [huggingface.co]
    get_it_at: https://huggingface.co/settings/tokens
    key: {key: "...", a_day: 100}
  google:
    name: Google
    hosts: [www.googleapis.com]
    sign_in: https://accounts.google.com/o/oauth2/v2/auth
    tokens: https://oauth2.googleapis.com/token
    revoke: https://oauth2.googleapis.com/revoke
    more: {access_type: offline, prompt: consent}
    client_id: "..."
    client_secret: "..."
```

| Area | What it sets | Default |
| --- | --- | --- |
| Address | The main address, for the host and every app without [its own](03-routes-and-addresses.md#an-apps-own-address), already added in Cloudflare. Required. Browsers tie passkeys and saved keys to it, so changing it later loses both for everyone | |
| Listening | The port on 127.0.0.1, and the addresses that the tunnel’s requests come from (see [Reaching the host](03-routes-and-addresses.md#reaching-the-host)) | 7363; 127.0.0.1 and the gateway of the host’s own Docker network |
| Container | The Docker network, memory, CPU and data folder of the host’s own container. Only the start script reads it. The [runner’s container](18-sandbox.md#around-the-vm) follows the limits for sandboxes | 1 GB and 1 CPU |
| Repos | Each repo’s name, address and access token, or a `folder` on the machine in place of the address, for development, how the host hears about new commits (a webhook, a timer or both), and whether it watches for new folders | None |
| Services | The [outside services](21-outside-services.md#connected-accounts) that lambdas can use: the `hosts` their tokens and keys are for, and either the `sign_in`, `tokens` and `revoke` addresses with `client_id`, `client_secret` and `more` for what else the sign-in address wants, or `get_it_at`, the `fields` of a key if it has more than one, and the host’s own `key` with how many times `a_day` it is given out | None |
| Public sites | The port and container of the site server: its memory, CPU, speed and requests a minute from one visitor address. For each site, the most it can store and how many versions are kept, for how long | 7364; 128 MB, half a CPU, 5 MB a second, 300; 2 GB, 5 versions, 30 days |
| Public endpoints | How many run at once with how much memory and CPU, how many wait and for how long, the longest a call takes, calls a minute from one visitor address, calls a day for one endpoint, and the largest request | 1, with 512 MB and 1 CPU; 20, for 10 seconds; 10 seconds; 30; 5,000; 64 KB |
| Cloudflare’s limits | The longest wait for an answer, the size of each upload piece, and the time between heartbeats on a stream | 100 seconds, 8 MB, 20 seconds |
| Sandboxes | The runner, the most memory and CPU all sandboxes use together, and where the host asks for its own public address | Firecracker; 8 GB and 4 threads on the first machine |
| Nested calls | The part of that memory kept for them, and how deep they can go | 2 GB, and 3 GB from step 6 on; 5 deep |
| One sandbox | The memory and CPU a lambda gets if it does not ask | 256 MB, 1 CPU |
| Keeping warm | How long a sandbox stays ready for a lambda with no history, the longest for one with a history, how long a used one waits for its user, and the most kept ready for one lambda | 10 minutes, 1 hour, 5 minutes, 5 |
| Private addresses | The ones on the local network that lambdas, builds and outgoing webhooks may reach | None |
| Any public site | How many calls of [lambdas that may reach any site](18-sandbox.md#any-public-site) run at once, and the most downloads and connections for each | 2; 4 GB, 20 |
| Disk | The most disk the host uses, and how much of it is for images | 20 GB on the first machine, 8 GB of it for images. 100 GB and 12 GB [from step 8 on](26-build-order-and-later.md#room-on-the-disk) |
| People | The default limits for each user: memory, CPU, running lambdas, storage, requests a minute, and calls and jobs waiting | 2 GB, 2 threads, 10, 2 GB, 600, 1,000 |
| Signing in | Whether passwords can be used, who must have 2FA (`nobody`, `admins` or `everyone`), how many tries a minute one address gets, how many wrong codes lock an account’s codes and for how long, and how long a [home screen link](06-sign-in.md#on-the-home-screen) and a [link for another device](06-sign-in.md#sign-in-links) work | No; `nobody`; 60; 5, for 15 minutes; 30 minutes each |
| API keys | How long a new one lasts if its maker does not say, and how long a connector or client key can go unused before it stops | 90 days, 90 days |
| View links | How many requests a minute one visitor address gets, and how many lambda calls one link can start in a day | 120; 1,000 |
| Jobs | The most a lambda can ask for in `max_run` | 24 hours |
| Always-on lambdas | How many can be switched on, the memory they share out of what all sandboxes get, and how long one may be quiet | 5, 1.5 GB, 60 seconds |
| Logs | The most one page or lambda can write in a day in one instance, and the most all logs take together | 10 MB, 1 GB |
| Slow lambdas | How many calls in 7 days, and how long they usually take, before the Logs screen [suggests something](23-operations.md#slow-lambdas) | 100, 300 ms |
| Locks | How long one lasts if it is not renewed | 30 seconds |
| Linked computers | Whether people can link one, how many each, and the most memory and CPU one run may use there | Yes; 5; 1 GB and 1 CPU |
| Sizes | The largest doc, call, batch, entry, message and job note | See [Size limits](09-data.md#size-limits) |
| Queries | The most docs one can read when no index fits | 10,000 |
| Updates | How often images are rebuilt, the hosts a build may reach, how many builds run at once, and the most time, download and disk one gets | Monthly; the usual package sites; 1; 10 minutes, 2 GB, 4 GB |
| Updating the host | How long private jobs and running calls may take to end, how long jobs have to save their place, how long the check may take, and how much of the disk has to be free | 10 minutes, 100 seconds, 30 seconds, 60 seconds, 5 GB |
| Keeping | Unfinished uploads, idempotency results, the activity log, app usage counts, closed problem reports, and removed collections and instances | 24 hours, 24 hours, 1 year, 1 year, 30 days, 30 days |
| Notifications | Whether devices can be notified, the other senders, such as iPB and Pushover, with their app tokens, how long the list is kept, how long a failed one is tried again, and the most one app can send a person | Devices on, no others; 30 days; 1 day; 60 an hour |
| Channels | How many messages a second one page can send | 20 |
| Coming back online | How much of a job’s output is kept for a device that was away | 1 MB |
| Alerts | Where the owner’s go, how many failures in a row set one off, and how full a storage limit gets first | The owner’s notifications; 3; 90% |
| Invites | How long one lasts if its maker does not say | 7 days |
| Asking for access | How many times a day one person can ask | 10 |
| Backups | Where they go, when, how many are kept, and when one is late | None; 02:00; 7 daily, 4 weekly and 12 monthly; 26 hours |
| Encryption | `encryption.level`: the [overall pick](10-encryption.md#the-overall-pick), `private`, `balanced` or `convenient`. Four details follow it unless they are set too: `encryption.host_access` and `encryption.key_access` (`none`, `chosen` or `all`), `encryption.owner_recovery` (`true` or `false`) and `encryption.show_recovery` (`shown` or `hidden`) | `balanced`; the details follow it |
| Tests | The machine with KVM that Firecracker tests run on | None |
| Restore test | The machine that holds the backup key and tests the latest backup, how often, and how many backups it keeps out of the EliteDesk’s reach | None; weekly; 4 |
| Watching the host | The machine that checks that the host is up, and how often | None; every 5 minutes |

The first machine’s numbers are starting points. It had 27 GB of memory and 132 GB of disk free on Dec 23, 2026, with the live apps running.

## Set on a screen, not in a file

These are about particular people, or happen once, so the host keeps them as records.

| What | Where |
| --- | --- |
| Who can open each app in an instance | People |
| A person’s role and end date, and invites | People |
| Which instances are [linked](07-people-and-permissions.md#linked-instances), and what each link allows | Host; only the owner |
| Announcements and planned maintenance | Host, or Instance for an announcement in one |
| One person’s own limits | People |
| One person’s own [overall pick](10-encryption.md#the-overall-pick) and its details | Security; only the owner |
| Whether a person can use [mirrors](14-copies-and-mirrors.md#who-can-use-it), and send copies to another instance. Off for everyone at first | People; only the owner changes it |
| What a lambda may use on a linked computer, and a lower cap for it | The helper’s own page, on that computer |
