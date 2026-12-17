# Functions and repos

## Functions

A function is any code that can run, in any language, that you drop in, and the host makes it callable on the web. It is often a whole module, not one file.

- The module holds only the function. UI pages are separate.
- Calls are never open: every call needs a key (session key, API key, scheduled-run key, hook key, view-link key or call key), scoped as in [Sign-in and session keys](04-sign-in-and-threats.md#sign-in-and-session-keys). An outside service that cannot send a key calls through an incoming webhook (see [Incoming webhooks](07-calls-and-contract.md#incoming-webhooks)).
- If the folder has a standard `Dockerfile`, the host builds the sandbox image from it once per Git tree hash and caches it. It also rebuilds each image monthly (see [Security updates](06-runtimes-and-updates.md#security-updates)). With none, the folder runs on a default base image. Either way the host has no per-language build logic.

## Repos and layout

The layout is the contract: no manifest files. A folder with the right shape works, and a folder without it does not. A lambda’s own Dockerfile is allowed and optional.

- **Pages and lambdas have separate parent folders.** Every folder directly inside `pages/` is a page, and every folder directly inside `lambdas/` is a lambda. The host ignores everything else in the repo.

```
my-repo/
  config.yaml          defaults for the whole repo (optional)
  pages/
    todo-board/
      index.html       required
      app.js, style.css, ...
      config.yaml
  lambdas/
    add-card/
      main             required, executable
      Dockerfile       optional
      config.yaml
```

- A folder in `pages/` with no `index.html`, or in `lambdas/` with no `main`, is not imported, and the owner is told why.
- Both repo styles work, with the same layout. A mono-repo has a global watcher that auto-imports each new folder in `pages/` and `lambdas/`. A single repo, which may hold just one of either, can be added on the fly, with an option to watch it for more.
- The entry point of a lambda is always an executable named `main` at the top of the lambda folder, like a Dockerfile’s ENTRYPOINT. A script starts with a shebang line (`#!/usr/bin/env python3`); a compiled lambda is a built binary. The host never knows or maps the language.
- `config.yaml` is the only settings file, and each folder can have one. The one at the top of the repo sets defaults, and each page's or lambda's own overrides them. It must be committed: some `.gitignore` files skip every `config.yaml`, so an import lists each page and lambda that came without one.
- `config.yaml` sets run mode: fresh process per call, or warm between calls. Both are options.
- `config.yaml` marks each lambda sync or async. A sync call waits and returns the result. An async call is for long tasks that do not finish at once: it returns a job ID right away, and the caller gets the status and result from the host later (see [Long jobs](07-calls-and-contract.md#long-jobs)).

### Setting up an app

An app is set up on the host, not in a repo, so it can use pages and lambdas from several repos. It is one more `config.yaml`, which the host keeps. The app's screen on the host edits it as a form or as raw text, and the API can change it too.

```yaml
name: Todo
icon: check
address: todo              # todo.<base domain>
pages:
  /: tools/pages/todo-board
  /reports: tools/pages/todo-reports
lambdas:
  - tools/lambdas/add-card
```

- The form and the raw text are the same file, so a change in one shows in the other.
- The host checks the file before saving it. It refuses a page or lambda that does not exist, an address already in use and two pages on one path, and says which line is wrong.
- Every save keeps the version before it, so a change can be undone.
- The lambdas a page calls come from that page's own `config.yaml`. The app's list is for showing and managing them as part of the app, including as tools on its [Claude connector](07-calls-and-contract.md#claude-connectors), and gives no access.
