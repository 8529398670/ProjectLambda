# ProjectLambda

ProjectLambda is a self-hosted home for small web apps, something like a private AWS Lambda with the login, the database and the encryption already built in. It runs on one machine of your own, behind a Cloudflare tunnel.

You write the part of an app that is unique: a page in plain HTML, CSS and JavaScript, and, if it needs one, a small program that runs on the server. You push that to Git. The host puts it online and does everything else.

## Why it exists

Every small web app needs the same things before it can do anything: a server, a database, accounts, sign-in, sessions, file uploads, encryption, backups, a way to deploy. With ten apps, all of that exists ten times, and each fix has to be made ten times.

Here it exists once, in the host. All apps share one address and one sign-in, and a todo board is only the code of a todo board.

| The app brings | The host does |
| --- | --- |
| Its pages | Accounts, sign-in and devices |
| Its lambdas, in any language | Storing docs and files, with undo |
| A short file with its name and its pages | End-to-end encryption |
| | Running lambdas, each walled off in a virtual machine |
| | Long jobs that go on when the page is closed |
| | Going live from Git, and back to the version before |
| | Logs, backups and exports |

## What an app looks like

An app is made of folders in a Git repo. There is no server to write, no build step for the page and no database to set up.

```
my-apps/
  pages/
    notes/
      index.html       the page
      app.js
      config.yaml      what the page may use
  lambdas/
    count-words/
      main             any executable: a script or a compiled program
      Dockerfile       optional, for a lambda that needs more than the usual image
      config.yaml      what the lambda may use
  setup/
    notes.yaml         the name of the app, its icon and its pages
```

A **page** saves and reads its data by itself, through a small library that the host gives it:

```js
await host.docs.create( "notes" , { title: "Milk" , text: "Two bottles" } );
const notes = await host.docs.list( "notes" );
```

A **lambda** is for what a browser cannot do, such as using a secret, reaching another site or running ffmpeg. It is a program that reads JSON and writes JSON, and it runs only while it is needed:

```python
#!/usr/bin/env python3
import json , sys

call = json.load( sys.stdin )
words = len( call[ "input" ][ "text" ].split() )
json.dump( { "result": { "words": words } } , sys.stdout )
```

The page calls it with `await host.call( "lambdas/count-words" , { text } )`.

A whole example is in [`skill/host-app/example/`](skill/host-app/example/), with the same lambda in Rust, Go, Python and JavaScript. Two real apps, a todo board and one that finds the slides in the video of a lecture, are in [ProjectLambdaApps](https://github.com/8529398670/ProjectLambdaApps).

## How it works

```
browser ── Cloudflare tunnel ── host ── runner ── a virtual machine for each lambda
                                 │
                                 ├── docs and files, encrypted
                                 └── Git repos, checked for new commits
```

1. You sign in once, at the one address of the host. Its home screen lists your apps.
2. Each app opens in a locked frame. The page never sees your keys, and reaches only the collections, lambdas and sites that its `config.yaml` lists.
3. Docs are encrypted in the browser before they are sent. When a page calls a lambda, the host starts it in a sandbox and passes on its answer.
4. When you push a commit, the host fetches it, builds the lambdas that changed and tries them. If they pass, the new version is live. If not, the old one stays.

The words that come up everywhere:

| Word | What it is |
| --- | --- |
| Page | A folder with an `index.html` |
| Lambda | A folder with a program, `main`, that runs for each call |
| App | A name, an icon and a list of pages. Several apps can share a page or a lambda |
| Doc | One saved thing, such as a card or a note, with files attached if it needs them |
| Collection | A named set of docs. Several apps can use the same one |
| Instance | A group of people with data of their own, such as a family or a lab, walled off from the others |

## Who can read what

- **Docs are end-to-end encrypted by default.** The host stores them but cannot read them, so neither can someone with a stolen disk or a copy of a backup. The owner can set a collection to be readable by the host instead.
- **A lambda sees only the docs that a page passes to it.** Their keys are in the memory of the host during that call, and are never stored.
- **Cloudflare carries the traffic but cannot read it.** What the browser and the host send each other is encrypted once more inside HTTPS.
- **Lambdas are kept apart.** Each runs in a Firecracker virtual machine with no network card, and reaches only the sites that it lists.

It does not protect against a host that has itself been taken over, because the host also serves the code that does the encrypting. Cloudflare delivers that code, so it could change it, and it still sees who connects and when. [The threat model](PLAN/16-threat-model.md) says what is covered and what is not.

## What works today

It is in use by its owner, and still being built.

- **Works**: all of the above, one person with several accounts, undo, jobs, backups, moving an app to another host, and packing one to run without the host.
- **Works too**: other people, with sharing, groups and links, live updates between devices, working offline, API keys for scripts, connectors for Claude, notifications on a phone or computer, schedules, webhooks in both directions, apps that run elsewhere such as a browser extension, and accounts at outside services such as Google.
- **Being built now**: programs outside the host, connected accounts and public sites.

[The plan](PLAN/README.md) describes the whole design, including what is not built yet. [Step 7](PLAN/steps/7.md#progress) shows how far the current work is.

## Trying it on your computer

This needs Rust. It builds the host and runs it at http://localhost:7363:

```bash
scripts/run.sh
```

In a second terminal, this prints a link that signs you in as the owner:

```bash
scripts/run.sh owner-link
```

This way of running is for development only: lambdas are then ordinary programs, without a sandbox.

## Running it for real

This needs a Linux machine with Docker and KVM (`/dev/kvm`), and a Cloudflare tunnel with a route to port 7363.

Use Linux 6.12 or newer (`uname -r`). Each program of the runner has a wall of its own around it, made with Landlock, a part of Linux that got its last needed piece in 6.12. On an older one everything still runs, but that wall keeps out less or is missing, and `docker logs projectlambda-runner` has a warning about it each time the runner starts.

1. Run `docker/run.sh`. The first time, it makes `config/config.yaml` and `config/secret.key` and stops.
2. Write the address of the host in `config/config.yaml`, and keep a copy of `config/secret.key` somewhere safe. Nothing else can open the data.
3. Run `docker/run.sh` again. It builds the host and starts it.
4. Run `docker/host.sh owner-link` and open the link that it prints.

If an app is to have a public site, the tunnel also needs a route from the address of that site to port 7364. A small program of its own answers there, so the sites stay up while the host is updated.

Then add a repo and an app, here or in the settings of the host in the browser:

```bash
docker/host.sh add-repo apps https://github.com/8529398670/ProjectLambdaApps
docker/host.sh add-app - < todo.yaml
```

`todo.yaml` is a copy of [the one in that repo](https://github.com/8529398670/ProjectLambdaApps/blob/master/setup/todo.yaml). From then on each new commit goes live by itself, and `docker/host.sh releases` shows how far everything is.

All settings are explained in [`config/config.example.yaml`](config/config.example.yaml), and `docker/host.sh help` lists every command.

### Updating

`docker/run.sh` is also how a new version of the host comes. It tries the version before anyone gets in, and puts the old one back if it does not work. `docker/run.sh previous` goes back by hand. Before each new version the host copies its records, sealed and beside the data, and `docker/restore.sh local` puts them back if a version has damaged something.

Building is hard work for the machine that runs the host, so another one can do it. `git config projectlambda.ship-to <ssh name>` says there which machine gets the images, and `docker/ship.sh` builds those of the newest commit and sends them. `gitPushUpdate.sh` does that before each push. `docker/run.sh` then starts them and compiles nothing. Without them it builds only for somebody at a terminal, or with `--build`.

### Backups

Backups are optional, and go to any place that [rclone](https://rclone.org) on the machine knows, such as Google Drive.

- `docker/host.sh save-keys` prints the keys that open them, which only the owner keeps.
- `backups.to` in `config/config.yaml` says where they go, and `docker/run.sh` sets up a timer that sends them.
- `docker/restore.sh <place> < saved-keys` puts the whole host back in an empty checkout.
- `scripts/restore-test.sh install <ssh name>` has another machine try that each week, and the host says so when it fails or stops.

### Messages when something is wrong

The host sends the owner a message through Pushover or iPB, as `alerts` in `config/config.yaml` says, and a notification to each device that they turned it on for. A host that is down cannot do that, so `scripts/watch.sh install <ssh name>` has another machine look every 5 minutes.

### People and lost keys

| Command | What it does |
| --- | --- |
| `docker/host.sh invite <instance>` | Prints a link that gives somebody new an account in an instance, with keys that the host never sees |
| `docker/host.sh owner-link --sign-out` | Signs out every device of the owner, and prints a new link |
| `docker/host.sh owner-link --reset-2fa` | Takes away the owner's sign-in codes, for a lost phone, and prints a new link |
| `docker/host.sh maintenance end` | Ends planned maintenance at once, or calls it off |
| `docker/host.sh carry list` | Shows who is being moved to another instance, and how far that is |
| `docker/host.sh new-secret-key` | Gives the host another `config/secret.key`, if somebody may have seen it |
| `docker/host.sh start-over` | Lets an owner without any passkey, device or recovery key make a new one |

The owner can bring back somebody who has lost every device. So the owner’s own browser could also open their docs, and the host itself cannot.

## Taking an app somewhere else

**To another host**, with its data: the Apps screen or `docker/host.sh export <app> > file` makes an export. The Apps screen of the other host, its setup, or `docker/host.sh import - < file` takes it in. `docker/restore.sh <place> --only <what> --to <file>` makes one from a backup.

**Out of the host**, in a container of its own that needs nothing else: `docker/pack.sh <app> > file` makes it, with the code and the settings but without docs and secrets. On any machine with Docker:

```bash
docker load < todo.tar
docker run --rm projectlambda-todo example-config > config.yaml
docker run -d --name todo --stop-timeout 45 -p 127.0.0.1:7363:7363 \
  -v "$PWD/config.yaml:/app/config/config.yaml" -v todo:/app/data --device /dev/kvm \
  --cap-drop ALL --cap-add SETUID --cap-add SETGID --cap-add SYS_CHROOT --cap-add MKNOD --cap-add CHOWN \
  projectlambda-todo
docker exec todo host owner-link
```

- The first screen can take in an export with its docs. A newer file with the same volume brings a newer version of the app.
- The volume has everything, also the key that opens it, so whoever has a copy of it can read what the host can read.
- On a machine without `/dev/kvm`, leave out `--device` and write `runner: processes` in `config.yaml`. Then each lambda has a user and a folder of its own in place of a virtual machine, which keeps it less apart from the rest: it can also reach sites that its `allowed_hosts` leaves out. The Host screen lists what else is weaker.
- With `docker/pack.sh <app> --portal`, ProjectPortal can show the app, check it and sign the owner in. The Host screen of the packed app has a button that makes a key for that, and so does `docker exec todo host portal-connect [--days 90] [--sign-me-in]`. The key opens no docs, and making another one ends the one before. Without `--portal`, nothing of this is in the file.

## Building apps

- `skill/host-app/` is a skill for Claude that builds such apps, and `scripts/skill.sh` links it into the skills folder of this machine. Its [references](skill/host-app/references/) are also the documentation for people: [pages](skill/host-app/references/pages.md), [lambdas](skill/host-app/references/lambdas.md) and [every setting](skill/host-app/references/config.md).
- `host check <folder>` says what is wrong with a repo before it is pushed. With `--run` it also calls the lambdas that changed with their samples, on this machine and without a sandbox. In development it is `scripts/run.sh check <folder>`.

## Working on the host

The host is written in Rust, with [redb](https://github.com/cberner/redb) as its database.

| Folder | What is in it |
| --- | --- |
| `src/` | The host |
| `crates/` | The runner, which starts the virtual machines, and the program inside each of them |
| `shell/` | What the browser loads first: sign-in, the home screen, settings and encryption |
| `lib/` | The library and the styles for the pages of apps |
| `docker/` | Everything for the deployed host |
| `scripts/` | Everything for development |
| `PLAN/` | The design, and the progress of each step |

`scripts/test.sh` runs the tests: `full` for all of them, `minimal` for the basics, and `changed` for what the changes since the last commit need. Those of the virtual machines need a machine with KVM and Linux 6.12 or newer: on an older one, which the Linux under Docker on a Mac can be, `only_what_is_allowed_goes_through` fails with “this test needs a kernel with Landlock”, and nothing is wrong with the code. `iphone` needs a Mac with Xcode. The repo with the apps has tests of its own, which use the host in this folder and the helpers in `tests/browser/`.

`scripts/format.py` formats the Rust, Python and JavaScript, in place of `cargo fmt`, which would take the spacing out again. Lines that close several brackets end in `});`. For `} );`, set `closing_brackets = spaced` in `.editorconfig` and run it again.

## Files from others

They are taken as they are, and `scripts/format.py` leaves them alone.

| File | What | License |
| --- | --- | --- |
| `shell/vendor/sodium.js` | [libsodium.js](https://github.com/jedisct1/libsodium.js) 0.8.4, `dist/browsers-sumo/sodium.js`. SHA-256 `5d6f10ef3e530b45536ee0aa40fa54a46220cc78984df6992a9d48e9a741e8f7` | ISC, in `sodium.LICENSE.txt` beside it |
| `shell/vendor/qrcode.js` | [QR Code Generator](http://www.d-project.com/) | MIT |
| `shell/vendor/zxing_reader.js` and `.wasm` | [zxing-wasm](https://github.com/Sec-ant/zxing-wasm) 3.1.9, `dist/iife/reader/index.js` and `dist/reader/zxing_reader.wasm`. SHA-256 of the `.wasm` `98354cd653ca45dd875673c34ab4b0e995672f3eda758d6ab79a1ed8b77811f1` | MIT, in `zxing_reader.LICENSE.txt` beside it. It has [zxing-cpp](https://github.com/zxing-cpp/zxing-cpp) in it, which is Apache 2.0 |
| `lib/vendor/bootstrap.min.css` | [Bootstrap](https://getbootstrap.com/) 5.3.8 | MIT |
| `lib/vendor/bootstrap-icons.min.css` and its font | [Bootstrap Icons](https://icons.getbootstrap.com/) 1.13.1 | MIT |
