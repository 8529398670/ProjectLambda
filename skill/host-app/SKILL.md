---
name: host-app
description: Build an app for ProjectLambda, the owner's self-hosted serverless host. An app is a page and, if it needs one, a lambda in a Git repo, and the host does sign-in, storage, encryption, files and jobs. Use this whenever the user wants a new app, page, tool, tracker, board or lambda "for the host", "on ProjectLambda" or in ProjectLambdaApps, wants to change one that is there, or wants an existing web app rebuilt for the host. Not for a server of its own, which is what the webserver skills are for.
---

# An app for the host

An app is one or more **pages** (plain HTML, CSS and JavaScript) and **lambdas** (a program for each call). The host has everything that apps share: accounts, sign-in, docs, end-to-end encryption, files, jobs, logs and releases. So never write a server, a login, a database or a build step for the page.

This skill is a folder in the host's own repo. `example/` beside this file is a whole repo with one small app that works. The host's tests run it, so copy from it and not from memory.

| Read | When |
| --- | --- |
| [references/pages.md](references/pages.md) | Always, before writing a page |
| [references/lambdas.md](references/lambdas.md) | Before writing a lambda |
| [references/tests.md](references/tests.md) | Before writing tests |
| [references/config.md](references/config.md) | For every key of each `config.yaml` |
| [references/lists.md](references/lists.md) | For the exact names of verbs and error codes. It is made from the host's code |
| `lib/host.js` in the host's repo | For what each function of the page library takes and gives |

The host's repo is two folders above this one. Find it with `cd -P "$( dirname <this file> )/../.."`, because this folder is usually reached through a link.

## The way to work

1. **Find the repo.** Apps go into the repo that the user names, or else into `ProjectLambdaApps` beside the host's repo. If that is there, look at an app in it first and follow its style. For a new repo, copy `example/` to a folder beside the host's repo, with `cp -R <this folder>/example <new folder>` and whole paths, and then `git init`. Take out what is not needed: the notes, the lambdas in other languages, and their tests. These files name the example: `scripts/test.sh` (the line with `count_words.py`), `tests/playwright.config.js` (the app and its page), `tests/notes.js`, and `setup/notes.yaml`. Never change the host's repo for an app. Before a command that writes, make sure that you are in the right folder: `cd <folder> && …`.
2. **Decide the parts**, with the table below. Do not ask the user about what the table answers.
3. **Write the page**, starting from `example/pages/notes/`, and its `guide.md`.
4. **Write the lambda**, only if there has to be one, starting from the folder in `example/lambdas/` for its language.
5. **Write `setup/<app>.yaml`**, with the pages of the app.
6. **Write tests**, starting from `example/tests/`: what the app does, and its layout at five sizes.
7. **Run `scripts/test.sh`** of the repo. It runs `host check --run`, which says at its end that the host would take all of it, the tests of the lambdas and the browser tests. The first time it builds the host, which takes minutes, so give it a long time or run it in the background. `scripts/test.sh browser --project=chromium` is enough while you build. Look at **every** picture of one browser in `tests/test-results/`, also those of the phone on its side. A layout can pass the test and still look wrong.
8. **Ship it** as the repo does it. After the push, `docker/host.sh releases --wait` on the host's machine says whether all of it is live. A new app needs one command there, once: `docker/host.sh add-app - < setup/<app>.yaml`.

## Deciding the parts

| The app has to | Use |
| --- | --- |
| Save something | A doc for each thing that is changed or listed by itself: a card, a note, a recipe. Not one doc with everything in it, and not one for each field |
| Say how something went over time, such as pages read or money spent | A second collection with a doc for each time, with its day, written in the same `batch`. Add them up with `totals`. When the thing itself is deleted, decide what goes with it, and delete that in the same `batch` |
| Add, change, delete, sort, search or count its docs | The page itself, with `host.docs`. No lambda |
| Do many changes together | `host.docs.batch`, which does all of them or none |
| Keep a picture, a recording or a document | A file attached to a doc, with `host.files` |
| Reach another site, use a secret, or run a program such as ffmpeg | A lambda. A page can only load pictures, media, fonts and styles, and send requests, from sites in its `allowed_hosts` |
| Do something at a time, or when a doc changes, while nobody is there | `host.schedules` runs a lambda. See [pages.md](references/pages.md#schedules) |
| Stay connected to another service, or look every few seconds | A lambda that stays. See [lambdas.md](references/lambdas.md#lambdas-that-stay) |
| Take what another service sends, such as a payment or a mail | A lambda that the owner gives a webhook on the screen People. See [lambdas.md](references/lambdas.md#webhooks-that-come-in) |
| Do something that takes more than a few seconds | A job: `host.start`, then `host.follow`. The page can be closed meanwhile |
| Tell somebody something while the app is closed | `host.notify`, or a lambda with `notify`. See [pages.md](references/pages.md#notifications) |
| Show something to everybody, without an account | A lambda that writes a public site. See [lambdas.md](references/lambdas.md#public-sites) |
| Use somebody's account at another service, such as Google Drive | A connected account. See [lambdas.md](references/lambdas.md#connected-accounts) |
| Have a browser extension or a program of its own | A client. See [scripts.md](references/scripts.md#an-app-that-runs-elsewhere) |
| Show an answer bit by bit | `host.stream` |
| Take back what someone did | Nothing. Every change of a doc or a file can be undone by itself. See [Undo](references/pages.md#undo) for changes that belong together |
| Be used by several people | A group for each thing that is shared as a whole, such as a board, and for a single doc `host.share` or `<host-share>`. Hide what the `can` of the doc does not allow, and say that it can only be read |
| Show at once what others change | `host.docs.watch` in place of `get` and `list`. Keep what somebody is typing right now |
| Work without a connection | Nothing. Only what needs the host, such as a lambda, is switched off with `host.onOnline` |
| Remember something only for now, such as an open tab | The view, which is in the address, or a variable |

**Which language**: Rust as a `main.wasm`, unless something speaks against it. It starts in a few milliseconds and needs no image. JavaScript as a `main.js` is right for something short, and needs nothing to be built. Python, or an image, is right for a library or a program that these have no match for, such as numpy or ffmpeg. See [the kinds of lambda](references/lambdas.md#the-kinds-of-lambda).

**One lambda or several**: start with one, and tell it what to do in a field such as `action`. Split one off only if it needs another secret, site, collection, tool or much more memory, or if it is a long job and the rest answers at once.

**Who can read the docs**: nothing has to be decided. Collections are end-to-end encrypted, and the same code works if the owner makes one host-readable. So always pass `docs` to `host.call` and `host.start`. A collection has to be host-readable only if something must read or change it while nobody has the page open. A schedule or webhook that only adds docs works with either kind. Then say so to the user, because it is their choice.

**Claude as a user of the app**: nothing has to be built. Every page with collections needs a `guide.md` that says what its docs mean. See [Claude](references/pages.md#claude).

**A script or a program on another machine** that uses the docs or calls a lambda needs an API key and the library or command in [scripts.md](references/scripts.md).

**Not there yet**: a live picture of the camera inside a page, and `localStorage`. A photo, a video, a code and the place come from the panel of the shell, with [`host.camera` and `host.place`](references/pages.md). Tell the user when an app would need one, and build what works without it.

## Rules that `host check` cannot find

- **A page never has the last word.** Any page or lambda that lists the collection can write a doc, so a field can be missing or have another type. Read it as `String( doc.data.title ?? "" )`.
- **Say it when something was not saved**, keep what the person wrote, and offer to try again. The library already tries again for 30 seconds.
- **Every view has an address**, set with `host.go`, so that Back, a reload and a bookmark work.
- **Nothing that is private goes into a log**: not in `host.log`, not in stderr.
- **A lambda can run twice.** A call that broke off is made again. Docs change once anyway, but anything outside the host has to stand a repeat.
- **No personal details in the repo**, as it can be public: no names, addresses, links or keys. A secret is only named in `config.yaml`, and the owner enters its value on the host.
- **Plain, short texts** in `language.yaml`, and none in the HTML or the code.
