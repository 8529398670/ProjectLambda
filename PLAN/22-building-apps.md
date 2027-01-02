# Building apps

Most pages and lambdas will be written by Claude, so the plan includes what Claude needs to get them right the first time. It is three things: a skill, a check, and a way to see that a push went live. [Local development](#local-development) covers running all of it on a laptop.

## Which language

**New lambdas are written in Rust by default.** This is the owner’s choice for how lambdas are written, not a rule of the host, which still takes [any language](02-functions-and-repos.md#functions).

- **Why**: Rust compiles to WebAssembly, and [that runner](18-sandbox.md#the-webassembly-runner) starts a lambda in a few milliseconds, where a VM takes about a second.
- **A Rust lambda is a `main.wasm`**, unless it needs something that runner does not have. That file is built on the development machine and committed beside its source, so the host never compiles it. Otherwise it is a static binary named `main`, which its `Dockerfile` builds.
- **JavaScript** is right for something short. As a `main.js` it needs no build, but it calculates much slower.
- **One from before can move**: everything that talks to the host is in one module, because a `main` posts to a local address and a `main.wasm` [calls functions](18-sandbox.md#how-it-calls-the-host). The rest uses only crates that build for `wasm32-wasip1`, and no threads, sockets or files.
- **Another language** is right when a lambda needs a library that Rust has no good match for. One that runs other programs, such as ffmpeg, stays a `main` in any language.
- **Lambdas that already work** are not rewritten only for this.

## One lambda or several

A lambda can do one thing or many, because it is [a whole module](02-functions-and-repos.md#functions). Every call to a lambda costs a trip through the host, and sometimes a sandbox to start, so an app cut into many tiny lambdas gets slow.

- **Start with one.** Things that use the same collections and are used together go in one lambda. `cards` can sort, import and tidy up, and the page says which in a field of the input, such as `"action": "sort"`.
- **No lambda for simple changes.** A page adds, changes and deletes docs itself with the [doc verbs](09-data.md#data-without-versions). A lambda is for work that needs code away from the page.
- **Split one off** when a part needs something the rest should not have, or would hold the rest back:

| Reason to split | For example |
| --- | --- |
| Other rights | It uses a secret, an outside site or a collection that the rest does not need |
| Any site | It has to [fetch from any address](18-sandbox.md#any-public-site), which only a lambda with no docs or secrets may do |
| Other tools | It needs ffmpeg, and the rest is a small binary |
| Much more memory or time | It is a long job, and the rest answers in a moment |
| Another way of running | It is always on, or runs on the person’s computer |
| Used by other apps | A lambda that turns any doc into a PDF |

- **What combining costs**: every action gets the rights, memory, timeout and retries of the whole lambda, a mistake in one can break them all, and a Claude connector shows one tool for all of them. This is why the table comes first and speed second.
- **One call for many things**: a page that changes 50 cards sends them in one call, not in 50. A job over hundreds of slow items is different, and [splits into calls](17-calls-and-jobs.md#long-jobs) so that each can be tried again.
- **Shared code instead of a chain**: a small step that several lambdas need goes in a [shared folder](02-functions-and-repos.md#shared-code), and each runs it itself. One lambda calls another only when that one has rights or tools of its own.
- **The host never combines lambdas by itself**, because that would mix their rights without anyone deciding it. It shows when combining would help (see [Slow lambdas](23-operations.md#slow-lambdas)), and the change is made in the repo.

## The skill

The `host-app` skill does for apps on the host what go-webserver does for whole servers. Asking for a new app starts it.

- **What it knows**: the folder layout, every key in `config.yaml`, the verbs, the rules for pages, when to [combine or split lambdas](#one-lambda-or-several), and when to use a doc, a collection, a job, a schedule or an [always-on lambda](17-calls-and-jobs.md#always-on-lambdas). It also knows when a collection [has to be host-readable](10-encryption.md#which-mode-to-pick), and says so.
- **For a public site**, it splits pages into files and [shared parts](21-outside-services.md#updating-a-site), so that few changes touch every page. Lists that grow are numbered from the oldest page, so a new post changes only the newest one. It reaches for a [public endpoint](21-outside-services.md#public-endpoints) only when frozen files cannot do it.
- **For the screen**, it uses the [ready-made pieces](04-ui-pages.md#ready-made-pieces) and draws its own only for what is special about the app, and it adds the [accessibility](04-ui-pages.md#accessibility) tests.
- **What it copies in**: a working page with a `language.yaml`, and a working lambda in each of Go, Python, JavaScript and Rust. It starts from the Rust one unless there is a reason not to (see [Which language](#which-language)). Each has its `config.yaml`, a sample input for the health check and a test.
- **What it produces**: the folders in a repo, and the app’s `config.yaml` for the owner to paste in or send by API.
- **Where it lives**: in the host’s own repo, beside the code it describes. The lists of verbs, keys and error codes in it are made from the host’s code by its build, never typed by hand, so they cannot fall behind.
- **Installing it**: one command links it into the skills folder of a development machine.

## The check command

`host check` reads a repo and says what is wrong before anything is pushed. It uses the same code as the import, so what passes here is not refused there. It needs no running host, and finishes in seconds.

| It finds | For example |
| --- | --- |
| Folders that would not be imported | No `index.html`, two entry points, a `main` that is not executable |
| Mistakes in a `config.yaml` | An unknown key, a wrong value, or a file that `.gitignore` leaves out |
| Files that are not there | A script, style or picture that the HTML names |
| Names that lead nowhere | A lambda or shared folder in this repo that does not exist |
| Pages the browser would block | Inline scripts and styles, `eval`, or a site missing from `allowed_hosts` |
| Things that do not work in the locked frame | `localStorage`, cookies or a service worker |
| Lists that do not match the code | A verb call that names a lambda or collection the `config.yaml` leaves out |
| Text | A key the page uses that is not in its `language.yaml` |
| [Accessibility](04-ui-pages.md#accessibility) | A button, field or picture with no name, or zooming that is blocked |

- Each problem has the file, the line and what to do instead. An error stops the import, and a warning does not. What is only seen in the code of a page or lambda is always a warning, and the import shows the first few of these with the release.
- It reads the folder as a push would send it, so without what Git ignores. Code in `vendor/` and tests is not looked through.
- Names in another repo can only be checked against a host. With an API key for one, `host check` asks it; without one, it lists them as not checked.
- `host check --run` also builds each lambda that changed since the last push and runs it on its sample input with the local runner (see [Local development](#local-development)), as far as the machine has the tools for it.

## After a push

`host releases --wait` follows the newest commit until every set is live or has failed, prints one line for each piece, and fails if any of them did. Whoever pushed, a person or Claude, then knows the result without opening a screen. It uses an API key of the owner’s that can only read releases.
## Local development

One command runs the host on a laptop with a folder of lambdas and pages, using the local process runner and test data. Firecracker needs Linux with KVM, so Macs use the local process or container runner for daily work. Firecracker tests run over SSH on a Linux machine with KVM, whose address is set in the config, in a separate test copy of the host with its own data and with CPU, memory and disk caps, so they cannot disturb the live apps.

- Saving a file reloads the lambda or page.
- A public site opens at a port of its own on the laptop, served by the same site server.
- One command calls a lambda with sample JSON and prints the envelope and logs.
- `host check` finds mistakes before a push (see [The check command](#the-check-command)).
- The same tests run against the local runner and Firecracker, to catch differences before release.
