# Functions and repos

## Functions

A function is any code that can run, in any language, that you drop in, and the host makes it callable on the web. It is often a whole module, not one file.

- The module holds only the function. UI pages are separate.
- Calls are never open: every call needs a key (session key, API key, connector key, hook key, schedule key, trigger key, view-link key, send-link key or call key), scoped as in [Sign-in and session keys](04-sign-in-and-threats.md#sign-in-and-session-keys). An outside service that cannot send a key calls through an incoming webhook (see [Incoming webhooks](11-outside-services.md#incoming-webhooks)).
- If the folder has a standard `Dockerfile`, the host builds the sandbox image from it once per Git tree hash and caches it. It also rebuilds each image monthly (see [Security updates](09-runtimes-and-updates.md#security-updates)). With none, the folder runs on a default base image. Either way the host has no per-language build logic.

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
      main             required, executable (or main.wasm or main.js)
      Dockerfile       optional
      config.yaml
```

- A folder in `pages/` with no `index.html`, or in `lambdas/` with no `main`, `main.wasm` or `main.js`, is not imported, and the owner is told why.
- Both repo styles work, with the same layout. A mono-repo has a global watcher that auto-imports each new folder in `pages/` and `lambdas/`. A single repo, which may hold just one of either, can be added on the fly, with an option to watch it for more.
- Except for WebAssembly, below, the entry point of a lambda is always an executable named `main` at the top of the lambda folder, like a Dockerfile’s ENTRYPOINT. A script starts with a shebang line (`#!/usr/bin/env python3`); a compiled lambda is a built binary. The host never knows or maps the language.
- **WebAssembly**: in place of `main`, a folder can have a `main.wasm` or a `main.js`. It then runs in [the WebAssembly runner](13-sandbox.md#the-webassembly-runner), and does not need to be executable. A folder with more than one of the three is not imported.
- **On the person’s computer**: a WebAssembly lambda can run there instead of on the host, with `runs_on: computer` (see [Lambdas on your own computer](21-on-your-computer.md)).
- `config.yaml` is the only settings file, and each folder can have one (see the [config reference](14-config-reference.md)). The one at the top of the repo sets defaults, and each page's or lambda's own overrides them. It must be committed: some `.gitignore` files skip every `config.yaml`, so an import lists each page and lambda that came without one.
- `config.yaml` sets the run mode: a fresh sandbox for each call (the default), or one kept warm between calls from the same user.
- **The caller chooses whether to wait.** `call` waits and returns the result. `start` returns a job ID right away, and the caller gets the status and result from the host later (see [Long jobs](10-calls-and-jobs.md#long-jobs)). A lambda that always takes long can say `jobs_only: true` in its `config.yaml`, and then `call` gives back a job ID too.

### Setting up an app

Only the owner sets up an app. It is done on the host, not in a repo, so an app can use pages and lambdas from several repos. It is one more `config.yaml`, which the host keeps. The app's screen on the host edits it as a form or as raw text, and the API can change it too.

```yaml
name: Todo
icon: check
slug: todo                 # its place in the host’s address: /todo
instances: [lab, family]   # who has this app; plain links mean the first one
pages:
  /: tools/pages/todo-board
  /reports: tools/pages/todo-reports
lambdas:
  - tools/lambdas/add-card
```

- The form and the raw text are the same file, so a change in one shows in the other.
- The host checks the file before saving it. It refuses a page or lambda that does not exist, a slug that another app has or had, and two pages on one path, and says which line is wrong. It warns before a save that changes which instance is first, because plain links already shared would then open in a different one (see [Page addresses](03-routes-and-pages.md#page-addresses)).
- Every save keeps the version before it, so a change can be undone.
- The lambdas a page calls come from that page's own `config.yaml`. The app's list is for showing and managing them as part of the app, including as tools on its [Claude connector](11-outside-services.md#claude-connectors). It does not let a page call anything more.
