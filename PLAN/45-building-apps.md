# Building apps

Most pages and lambdas will be written by Claude, so the plan includes what Claude needs to get them right the first time. It is three things: a skill, a check, and a way to see that a push went live. [Local development](#local-development) covers running all of it on a laptop.

## The skill

The `host-app` skill does for apps on the host what go-webserver does for whole servers. Asking for a new app starts it.

- **What it knows**: the folder layout, every key in `config.yaml`, the verbs, the rules for pages, and when to use a doc, a collection, a job, a schedule or an [always-on lambda](40-calls-and-jobs.md#always-on-lambdas). It also knows when a collection [has to be host-readable](31-encryption.md#which-mode-to-pick), and says so.
- **What it copies in**: a working page with a `language.yaml`, and a working lambda in each of Go, Python, JavaScript and Rust (as WebAssembly). Each has its `config.yaml`, a sample input for the health check and a test.
- **What it produces**: the folders in a repo, and the app’s `config.yaml` for the owner to paste in or send by API.
- **Where it lives**: in the host’s own repo, beside the code it describes. The lists of verbs, keys and error codes in it are made from the host’s code by its build, never typed by hand, so they cannot fall behind.
- **Installing it**: one command links it into the skills folder of a development machine.

## The check command

`host check` reads a repo and says what is wrong before anything is pushed. It uses the same code as the import, so what passes here is not refused there. It needs no running host, and finishes in seconds.

| It finds | For example |
| --- | --- |
| Folders that would not be imported | No `index.html`, two entry points, a `main` that is not executable |
| Mistakes in a `config.yaml` | An unknown key, a wrong value, or a file that `.gitignore` leaves out |
| Names that lead nowhere | A lambda or shared folder in this repo that does not exist |
| Pages the browser would block | Inline scripts, `eval`, or a site missing from `allowed_hosts` |
| Things that do not work in the locked frame | `localStorage`, cookies or a service worker |
| Lists that do not match the code | A verb call that names a lambda or collection the `config.yaml` leaves out |
| Text | A key the page uses that is not in its `language.yaml` |

- Each problem has the file, the line and what to do instead. An error stops the import, and a warning does not.
- Names in another repo can only be checked against a host. With an API key for one, `host check` asks it; without one, it lists them as not checked.
- `host check --run` also builds each lambda that changed and runs it on its sample input with the local runner (see [Local development](#local-development)).

## After a push

`host releases --wait` follows the newest commit until every set is live or has failed, prints one line for each piece, and fails if any of them did. Whoever pushed, a person or Claude, then knows the result without opening a screen. It uses an API key of the owner’s that can only read releases.
## Local development

One command runs the host on a laptop with a folder of lambdas and pages, using the local process runner and test data. Firecracker needs Linux with KVM, so Macs use the local process or container runner for daily work. Firecracker tests run over SSH on a Linux machine with KVM, whose address is set in the config, in a separate test copy of the host with its own data and with CPU, memory and disk caps, so they cannot disturb the live apps.

- Saving a file reloads the lambda or page.
- One command calls a lambda with sample JSON and prints the envelope and logs.
- `host check` finds mistakes before a push (see [The check command](#the-check-command)).
- The same tests run against the local runner and Firecracker, to catch differences before release.
