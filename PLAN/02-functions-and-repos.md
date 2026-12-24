# Functions and repos

## Functions

A function is any code that can run, in any language, that you drop in, and the host makes it callable on the web. It is often a whole module, not one file.

- The module holds only the function. UI pages are separate.
- Calls are never open: every call needs a key (session key, API key, connector key, client key, hook key, schedule key, trigger key, view-link key, endpoint key or call key), scoped as in [Sign-in and session keys](06-sign-in.md#sign-in-and-session-keys). An outside service that cannot send a key calls through an incoming webhook (see [Incoming webhooks](21-outside-services.md#incoming-webhooks)). The only calls that strangers can start are those to a [public endpoint](21-outside-services.md#public-endpoints) that the owner has added.
- If the folder has a standard `Dockerfile`, the host builds the sandbox image from it once per Git tree hash and caches it. It also rebuilds each image monthly (see [Security updates](19-runtimes-and-updates.md#security-updates)). With none, the folder runs on a default base image. Either way the host has no per-language build logic.

## Repos and layout

The layout is the contract: no manifest files. A folder with the right shape works, and a folder without it does not. A lambda’s own Dockerfile is allowed and optional.

- **Pages and lambdas have separate parent folders.** Every folder directly inside `pages/` is a page, and every folder directly inside `lambdas/` is a lambda. Code that several of them use goes in `shared/` (see [Shared code](#shared-code)). The host ignores everything else in the repo.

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
      Dockerfile       optional. It can also be what makes main
      config.yaml
  shared/
    cards/             any files, used by the pages and lambdas that list it
```

- A folder in `pages/` with no `index.html`, or in `lambdas/` with no `main`, `main.wasm` or `main.js`, is not imported, and the owner is told why. With a `Dockerfile`, `main` can also come out of the build, as `/lambda/main` in the image.
- Both repo styles work, with the same layout. A mono-repo has a global watcher that auto-imports each new folder in `pages/` and `lambdas/`. A single repo, which may hold just one of either, can be added on the fly, with an option to watch it for more.
- Except for WebAssembly, below, the entry point of a lambda is always an executable named `main` at the top of the lambda folder, like a Dockerfile’s ENTRYPOINT. A script starts with a shebang line (`#!/usr/bin/env python3`); a compiled lambda is a built binary. The host never knows or maps the language.
- **WebAssembly**: in place of `main`, a folder can have a `main.wasm` or a `main.js`. It then runs in [the WebAssembly runner](18-sandbox.md#the-webassembly-runner), and does not need to be executable. A folder with more than one of the three is not imported.
- **On the person’s computer**: a WebAssembly lambda can run there instead of on the host, with `runs_on: computer` (see [Lambdas on your own computer](20-on-your-computer.md)).
- `config.yaml` is the only settings file, and each folder can have one (see the [config reference](24-config-reference.md)). The one at the top of the repo sets defaults, and each page's or lambda's own overrides them. It must be committed: some `.gitignore` files skip every `config.yaml`, so an import lists each page and lambda that came without one.
- `config.yaml` sets the run mode: a fresh sandbox for each call (the default), one kept warm between calls from the same user, or one that is [always on](17-calls-and-jobs.md#always-on-lambdas).
- **The caller chooses whether to wait.** `call` waits and returns the result. `start` returns a job ID right away, and the caller gets the status and result from the host later (see [Long jobs](17-calls-and-jobs.md#long-jobs)). A lambda that always takes long can say `jobs_only: true` in its `config.yaml`, and then `call` gives back a job ID too.

### Shared code

A page or lambda sees only its own folder. Code that several of them need goes in a folder directly inside `shared/`, and each one that uses it lists it:

```yaml
shared:
  - shared/cards           # in this repo
  - tools/shared/dates     # in another repo
```

- **Where it shows up**: as `shared/<name>/` inside the folder of whoever lists it, such as `shared/cards/format.js`. For a page, it loads from the page’s own address. For a lambda, the host puts it there before the build, so a `Dockerfile` can copy it. A WebAssembly lambda reads it from its package.
- **It is only files.** A shared folder has no `config.yaml`, no address and no rights of its own, and nothing can call it. Whoever lists it runs it as their own code.
- **Updates**: the version of a page or lambda is the hash of its own folder and of each shared folder it lists. When a shared folder changes, the host checks and releases everything that lists it, and nothing else. Sharing a folder does not tie two pieces together, so a lambda that fails its check stays on its last good version, with the old shared files, and the others go live (see [What goes live together](19-runtimes-and-updates.md#what-goes-live-together)).
- **Pins and rolling back**: a version always has the shared files it was released with, so going back brings those back too.
- **One level**: a shared folder cannot list another one. A page or lambda lists everything it needs.
- **Not imported**: a page or lambda that lists a shared folder that does not exist, that lists two with the same name, or that has a folder of its own named `shared`. The owner is told why.

### Setting up an app

Only the owner sets up an app. It is done on the host, not in a repo, so an app can use pages and lambdas from several repos. It is one more `config.yaml`, which the host keeps. The app's screen on the host edits it as a form or as raw text, and the API can change it too. Its [public sites](21-outside-services.md#public-sites) and [public endpoints](21-outside-services.md#public-endpoints) are the exception: they are changed only on the screen, signed in.

```yaml
name: Todo
icon: check
slug: todo                 # its place in the host’s address: /todo
address: https://todo.example.org  # optional: an address of its own
instances: [lab, family]   # who has this app; plain links mean the first one
pages:
  /: tools/pages/todo-board
  /reports: tools/pages/todo-reports
lambdas:
  - tools/lambdas/add-card
```

- The form and the raw text are the same file, so a change in one shows in the other.
- **From the machine**: `host add-app <file>` adds an app from a file, or from stdin with `-`, and makes the collections it needs in its first instance. It is how apps are added until the screen is built.
- The host checks the file before saving it. It refuses a page or lambda that does not exist, a slug that another app has or had, an address that is the host’s or another app’s, and two pages on one path, and says which line is wrong. It warns before a save that changes which instance is first, because plain links already shared would then open in a different one (see [Page addresses](03-routes-and-addresses.md#page-addresses)).
- Every save keeps the version before it, so a change can be undone.
- The lambdas a page calls come from that page’s own `config.yaml`, and the collections a lambda uses come from the lambda’s. The app's list is for showing and managing them as part of the app, including as tools on its [Claude connector](21-outside-services.md#claude-connectors). It does not let a page call anything more.
