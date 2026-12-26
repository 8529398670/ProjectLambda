# ProjectLambda

A self-hosted serverless host. It holds the parts every app shares (sign-in, sessions, users, sharing and storage), so each app is just its lambdas and UI pages.

**Status:** everything in steps 1 to 4 of [the plan](PLAN/README.md) is built, and [step 5](PLAN/steps/5.md) is being built. [The progress of step 4](PLAN/steps/4.md#progress) says what was built last. The first apps, a small todo board and one that finds the slides in a video, are in [ProjectLambdaApps](https://github.com/8529398670/ProjectLambdaApps), a repo of their own.

Pages and lambdas come from Git repos, or from folders during development. `docker/host.sh add-repo <name> <address>` adds one, and from then on each new commit on its main branch goes live by itself once its lambdas pass their checks. `docker/host.sh releases` shows how far everything is, and `docker/host.sh add-app - < app.yaml` adds an app that uses them. The owner can do the same in the browser, in the settings of the host.

`docker/run.sh` is also how a new version of the host comes. It tries the version before anyone gets in, and puts the old one back if it does not work. `docker/run.sh previous` goes back by hand. Before each new version the host copies its records, sealed and beside the data, and `docker/restore.sh local` puts them back if a version has damaged something.

Backups are optional. They go to any place that [rclone](https://rclone.org) on the machine knows, such as Google Drive. `docker/host.sh save-keys` prints the keys that open them, which only the owner keeps, and `backups.to` in `config/config.yaml` says where they go. `docker/run.sh` sets up a timer that sends them. `docker/restore.sh <place> < saved-keys` puts the whole host back in an empty checkout. `scripts/restore-test.sh install <ssh name>` has another machine do that each week and look at all of it, and the host says so when that fails or stops.

`docker/host.sh invite <instance>` prints a link that gives somebody new an account in an instance, with keys of their own that the host never sees. The owner can bring back somebody who has lost every device. So the owner’s own browser could also open their docs, and the host itself cannot.

An app moves with its data as an export: the Apps screen or `docker/host.sh export <app> > file` makes one, and the Apps screen of another host, its setup, or `docker/host.sh import - < file` takes it in. `docker/restore.sh <place> --only <what> --to <file>` makes one from a backup.

An app can also leave the host, in a container of its own that needs nothing else. `docker/pack.sh <app> > file` makes it, with the code and the settings but without docs and secrets. On any machine with Docker:

```bash
docker load < todo.tar
docker run --rm projectlambda-todo example-config > config.yaml
docker run -d --name todo --stop-timeout 45 -p 127.0.0.1:7363:7363 \
  -v "$PWD/config.yaml:/app/config/config.yaml" -v todo:/app/data --device /dev/kvm \
  --cap-drop ALL --cap-add SETUID --cap-add SETGID --cap-add SYS_CHROOT --cap-add MKNOD --cap-add CHOWN \
  projectlambda-todo
docker exec todo host owner-link
```

The first screen can take in an export with its docs. A newer file with the same volume brings a newer version of the app. The volume has everything, also the key that opens it, so whoever has a copy of it can read what the host can read. On a machine without `/dev/kvm`, leave out `--device` and write `runner: processes` in `config.yaml`. Then each lambda has a user and a folder of its own in place of a virtual machine, which keeps it less apart from the rest: it can also reach sites that its `allowed_hosts` leaves out. The Host screen lists what else is weaker.

With `docker/pack.sh <app> --portal`, ProjectPortal can show the app, check it and sign the owner in. The Host screen of the packed app has a button that makes a key for that, and so does `docker exec todo host portal-connect [--days 90] [--sign-me-in]`. The key opens no docs, and making another one ends the one before. Without `--portal`, nothing of this is in the file.

When something needs the owner, the host sends a message through Pushover or iPB, as `alerts` in `config/config.yaml` says. A host that is down cannot do that, so `scripts/watch.sh install <ssh name>` has another machine look every 5 minutes. Three commands help when a key is lost or somebody else has seen one: `docker/host.sh owner-link --sign-out` signs out every device, `docker/host.sh new-secret-key` gives the host another `config/secret.key`, and `docker/host.sh start-over` lets an owner without any passkey, device or recovery key make a new one.

`skill/host-app/` is a skill for Claude that builds such apps, and `scripts/skill.sh` links it into the skills folder of this machine. The example in it is a small repo with a page and the same lambda in Rust, Go, Python and JavaScript.

`host check <folder>` says what is wrong with a repo before it is pushed, and with `--run` it also calls the lambdas that changed with their samples, on this machine and without a sandbox. In development it is `scripts/run.sh check <folder>`.

`scripts/run.sh` builds the host and runs it at http://localhost:7363, and `scripts/test.sh` runs the tests: `full` for all of them, `minimal` for the basics, and `changed` for what the changes since the last commit need. Those of the virtual machines need a machine with KVM. The repo with the apps has tests of its own, which use the host in this folder and the helpers in `tests/browser/`. `scripts/format.py` formats the Rust, Python and JavaScript, in place of `cargo fmt`, which would take the spacing out again.

## Files from others

They are taken as they are, and `scripts/format.py` leaves them alone.

| File | What | License |
| --- | --- | --- |
| `shell/vendor/sodium.js` | [libsodium.js](https://github.com/jedisct1/libsodium.js) 0.8.4, `dist/browsers-sumo/sodium.js`. SHA-256 `5d6f10ef3e530b45536ee0aa40fa54a46220cc78984df6992a9d48e9a741e8f7` | ISC, in `sodium.LICENSE.txt` beside it |
| `shell/vendor/qrcode.js` | [QR Code Generator](http://www.d-project.com/) | MIT |
| `lib/vendor/bootstrap.min.css` | [Bootstrap](https://getbootstrap.com/) 5.3.8 | MIT |
| `lib/vendor/bootstrap-icons.min.css` and its font | [Bootstrap Icons](https://icons.getbootstrap.com/) 1.13.1 | MIT |
