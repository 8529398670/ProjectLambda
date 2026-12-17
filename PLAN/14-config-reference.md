# Config reference

Every setting in one place. The other parts explain why each one exists.

## Which file is which

| File | Where it lives | Who changes it |
| --- | --- | --- |
| A page’s or lambda’s `config.yaml` | In its folder in the repo | Whoever edits the repo |
| A repo’s `config.yaml` | At the top of the repo. It sets defaults for every page and lambda in it, with the same keys | Whoever edits the repo |
| An app’s `config.yaml` | On the host | The owner |
| A collection’s `config.yaml` | On the host | The owner, or someone who manages the collection |
| The host’s `config.yaml` | On the host | The owner |

- Every key is optional unless the table says otherwise.
- A key the host does not know gives a warning and is ignored. A wrong value stops only that one page, lambda, app or collection from being saved or released, and the host says which line it is on.
- Secrets, tokens and passwords never go in any of these files.

## Page

```yaml
lambdas:
  - lambdas/add-card             # in this repo
  - tools/lambdas/send-report    # in another repo
collections:
  cards: write                   # read, or write (which includes reading)
  reports: read
```

| Key | What it sets | Default |
| --- | --- | --- |
| `lambdas` | The lambdas the page can call | None |
| `collections` | The collections it uses, each `read` or `write` | None |
| `alias` | A readable name in place of the folder path | The folder path |
| `pin` | A commit to stay on | The latest commit |
| `keep_logs` | How long its error reports are kept | 30 days |

## Lambda

```yaml
run: warm
timeout: 30s
allowed_hosts: [api.example.com]
health: {title: "Test card"}
```

| Key | What it sets | Default |
| --- | --- | --- |
| `alias` | A readable name in place of the folder path | The folder path |
| `run` | `fresh`: a new sandbox for each call. `warm`: kept between calls from the same user | `fresh` |
| `jobs_only` | Always gives back a job ID, even to a `call` | `false` |
| `timeout` | The longest a waiting call may take | 100 seconds, which is also the most |
| `max_run` | The longest a job may take | 15 minutes, up to the owner’s cap |
| `retries` | How many times to try again after a failure | 0 |
| `lambdas` | The lambdas it calls | None |
| `accounts` | The connected services it uses, and the access it needs from each | None |
| `allowed_hosts` | The outside hosts it may reach | None |
| `memory`, `cpu` | What its sandbox gets | The owner’s default, up to the user’s cap |
| `scratch` | The size of its temporary disk | No disk |
| `ready` | `auto`, `always` or `never` keep a sandbox ready | `auto` |
| `runner` | Which sandbox runner to use | The host’s |
| `input`, `output` | What it takes and returns, as JSON Schema (version 2020-12) | None, so nothing is checked |
| `health` | A sample input that is safe to run at any time | None, so only the start is checked |
| `pin` | A commit to stay on | The latest commit |
| `rebuild` | Whether its image is rebuilt on the host’s timer | `true` |
| `keep_logs` | How long logs and output are kept | 30 days |
| `keep_results` | How long job results are kept | 7 days |

## App

```yaml
name: Todo
icon: check
addresses: [todo.example.com]
instances: [lab, family]
pages:
  /: tools/pages/todo-board
  /reports: tools/pages/todo-reports
lambdas:
  - tools/lambdas/add-card
```

| Key | What it sets | Default |
| --- | --- | --- |
| `name` | The app’s name. Required | |
| `pages` | Which page is on which path. At least one is required | |
| `addresses` | The routes already added in Cloudflare that show this app | None, so it cannot be opened yet |
| `instances` | Who has the app | None |
| `lambdas` | Lambdas to show with the app and offer on its Claude connector | Only those its pages list |
| `icon`, `color`, `description` | How it looks on the home screen | Plain |
| `listed` | Whether it shows on the home screen | `true` |
| `links` | Other links to show with it, such as its repo or its board | None |

Who in an instance can open the app is not in this file. An admin sets it on the host’s screen, for their own instance.

## Collection

```yaml
name: cards
new_docs: {seen_by: group, encryption: host-readable}
indexes:
  filter: [done, due]
  text: [title]
```

| Key | What it sets | Default |
| --- | --- | --- |
| `name` | Its name, which is unique in the instance. Required | |
| `new_docs.seen_by` | `maker`, `group` or `everyone` | `maker` |
| `new_docs.encryption` | `host-readable` or `end-to-end` | `host-readable` |
| `can_add` | The roles or groups that can add docs | Everyone except viewers |
| `indexes.filter`, `indexes.text` | The fields to keep ready for filters and sorting, and for text search. A field inside another is named by its [path](06-data.md#data-without-versions) | None |
| `keep_copies` | How long old copies of docs are kept | All for 30 days, then one a day for a year |
| `keep_trash` | How long the trash is kept | 30 days |

## Host

| Area | What it sets | Default |
| --- | --- | --- |
| Address | The host’s own address, for its screens, sign-in and the key frame. Required | |
| Cloudflare’s limits | The longest wait for an answer, and the size of each upload piece | 100 seconds, 8 MB |
| Sandboxes | The runner, and the most memory and CPU all sandboxes use together | Firecracker; the ceilings have to be set |
| Disk | The most disk the host uses, and how much of it is for images | 20 GB on the first machine; the image share has to be set |
| People | The default limits for each user | Have to be set |
| Jobs | The most a lambda can ask for in `max_run` | 24 hours |
| Updates | How often images are rebuilt, and the hosts a build may reach | Monthly; the usual package sites |
| Keeping | Unfinished uploads, idempotency results and the activity log | 24 hours, 24 hours, 1 year |
| Notifications | The senders, such as iPB and Pushover | None |
| Alerts | Where they go, and the limits that set them off | The owner |
| Backups | Where they go, and how many are kept | Google Drive; 7 daily, 4 weekly and 12 monthly |
| Encryption | `encryption.host_escrow` and `encryption.show_escrow` (see [Host escrow](07-encryption.md#host-escrow-owner-setting)) | Off; the second has to be chosen when the first is turned on |
| Tests | The machine with KVM that Firecracker tests run on | None |

How the host hears about new commits (a webhook, a timer or both), and whether it watches a repo for new folders, is set for each repo on the host’s screen.
