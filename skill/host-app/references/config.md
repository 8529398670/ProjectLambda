# Settings

A wrong value stops the release of that page or lambda, and `host check` says which line it is. It stops at the first one, and lists the warnings only once there is none. A key that is not here gives a warning. It needs a Git repo. Where the host is built already, `<host>/target/debug/host check .` runs it alone, with no Rust.

## `pages/<name>/config.yaml`

```yaml
collections:
  cards: write          # read, or write, which includes reading
lambdas: [lambdas/sort-list]
allowed_hosts: [tiles.example.com]
browser: [camera, location]   # what it may ask the person for
```

## `lambdas/<name>/config.yaml`

```yaml
timeout: 30s
collections:
  cards: write
allowed_hosts: [api.example.com]
secrets: [example_api_key]
health: {by: title}
```

| Key | For | What it sets | Without it |
| --- | --- | --- | --- |
| `collections` | Both | All the collections it uses, 100 at most, each `read` or `write`, also those in a `batch`. One that is new is made with the release. A page that passes docs to a lambda has to list the collection too | None |
| `lambdas` | Both | The lambdas it calls: `lambdas/<name>` in the same repo, `<repo>/lambdas/<name>` in another | None |
| `allowed_hosts` | Both | Other sites: `api.example.com`, `*.example.com` for all below it, `example.com:8443` for another port. For a page only for pictures, media, fonts, styles and requests. `any` is [every public site](lambdas.md#any-public-site), only for a lambda that lists no `collections`, `secrets`, `accounts` or `lambdas`, and no `undo` | None |
| `shared` | Both | Folders in `shared/` that are put inside this one, such as `shared/dates` | None |
| `keep_logs` | Both | How long its log is kept, in days | `30d` |
| `undo` | Lambda | The lambda that [takes back what this one did outside](lambdas.md#undo), such as `lambdas/unsend` | None |
| `alias` | Both | Another name in the same repo, such as `lambdas/new` | The folder |
| `pin` | Both | A commit to stay on | The newest |
| `timeout` | Lambda | The longest that a call may take, `100s` at most | `100s` |
| `health` | Lambda | A sample input, for the check before each release. It has to be safe at any time | It is only started |
| `browser` | Page | What it may ask the browser of the person for: `camera`, `microphone`, `location`, `follow_location`, `keep_awake` or `clipboard`. See [pages.md](pages.md#camera-sound-and-place) | None |
| `guide` | Page | A file beside it, such as `guide.md` with 8,000 bytes at most, that tells Claude what each collection holds and what its fields can be. See [pages.md](pages.md#claude) | None, and `host check` warns if the page has collections |
| `description` | Lambda | What it does, in 2000 characters at most. Scripts and Claude read it to choose a lambda | None |
| `input`, `output` | Lambda | [What it takes and gives](lambdas.md#what-it-takes-and-gives), as a JSON Schema | Anything |
| `secrets` | Lambda | The names of the secrets that it opens | None |
| `accounts` | Lambda | The [outside services](lambdas.md#connected-accounts) that it uses for the person, by name: what it wants to be allowed there, or `key` for a service with a plain key | None |
| `retries` | Lambda | How often a call that failed runs again, 10 at most | 0 |
| `memory`, `cpu` | Lambda | What it gets, such as `1GB` and `2`. A `main.wasm` or `main.js` can have 4 GB at most, and always has one processor | `256MB` and `1`, and `64MB` for a `main.wasm` or `main.js` |
| `scratch` | Lambda | The size of the disk at `/scratch`. Not for a `main.wasm` or `main.js` | No disk |
| `wasm` | Page | Whether it may run [WebAssembly](pages.md#webassembly) | `false` |
| `run` | Lambda | `fresh` for a new sandbox for each call, `warm`, or `always` for [one that stays](lambdas.md#lambdas-that-stay) | `fresh` |
| `ready` | Lambda | Whether a sandbox waits for the next call: `auto`, `always` or `never` | `auto` |
| `jobs_only` | Lambda | Whether each call is a job | `false` |
| `max_run` | Lambda | The longest that a job may take | `15m` |
| `keep_results` | Lambda | How long the result of a job is kept | `7d` |
| `rebuild` | Lambda | Whether its image is built again each month | `true` |

Times are written as `30s`, `15m`, `1h` or `7d`, and sizes as `500KB`, `1MB` or `2GB`.

The files of a page take 50 MB at most, those of a lambda 200 MB, and all pages of a repo 200 MB together. A YAML file takes 1 MB, and a repo has 50,000 files in `pages`, `lambdas` and `shared` at most. A large model or library belongs in the image of a lambda.

## `setup/<app>.yaml`

It is not read from the repo. The owner adds it to the host once, or fills in the same in the form under Apps.

```yaml
name: Todo
slug: todo
icon: check2-square
description: One board with three lists
pages:
  /: apps/pages/todo-board
```

| Key | What it sets | Without it |
| --- | --- | --- |
| `name` | The app's name | Required |
| `pages` | Which page is at which path: `<repo>/pages/<name>`. The name of the repo is the one it has on the host | Required |
| `slug` | Its place in the host's address, such as `/todo` | Made from the name |
| `icon` | The name of a Bootstrap icon | A plain one |
| `color` | A color in quotes, such as `"#3478f6"` | Plain |
| `description` | One line for the home screen | None |
| `listed` | Whether it is on the home screen | `true` |
| `links` | Other links to show with it on the home screen, by name, such as `Repo: https://example.com/repo` or `Board: /todo` | None |
| `offline` | The most that can be done while the host is away: `edit`, `read` or `off`. The instance and each collection can allow less | `edit` |
| `instances` | Who has the app, by the short names of the instances | `add-app` puts in the first one |
| `lambdas` | More lambdas that belong to it | Those of its pages |
| `clients` | Parts of it that run elsewhere, such as a browser extension, by name. Each has `origins`, `collections` and `lambdas`: see [scripts](scripts.md#an-app-that-runs-elsewhere) | None |
| `sites` | Websites that everybody can read, by name: see [public sites](lambdas.md#public-sites). Each has `address` and `published_by` (lambdas), and if needed `instance` (when the app has several), `allowed_hosts` (what its pages may load from) and `framed_by` (who may show it in a frame) | None |
| `address` | An address of its own, which the owner has to set up first | Its slug |
