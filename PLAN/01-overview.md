# Overview

## Goal

One host holds the shared parts of every app, so each app is just its lambdas and UI pages. Today each Go or Python web app needs its own database, user cookie and sign-in flow. With the host there is one sign-in for every app and one address, unless an app is given [its own](03-routes-and-addresses.md#an-apps-own-address), and changes to auth and the rest happen once, in one package. Apps are easier to maintain and to build over time.

- Self-hosted, and always behind a Cloudflare tunnel. The tunnel only carries the traffic: code and data stay on the host, and the host never handles domains, HTTPS or certificates itself (see [Reaching the host](03-routes-and-addresses.md#reaching-the-host)).
- One sign-in for the owner opens all of their accounts, which stay walled off from each other (see [The owner’s own accounts](07-people-and-permissions.md#the-owners-own-accounts)).
- Cloudflare carries the traffic but cannot read what the browser and the host send each other (see [The sealed connection](10-encryption.md#the-sealed-connection)).
- Docs are end-to-end encrypted by default, and the owner can still get a locked-out person back in (see [The owner key](10-encryption.md#the-owner-key)). One [overall pick](10-encryption.md#the-overall-pick) makes all of it more private or more convenient.
- No data versions and no migrations, ever (see [Data without versions](09-data.md#data-without-versions)).
- Written in Rust, on Tokio and hyper, with redb as its database. What sign-in and the headers do comes from the go-webserver skill, but none of its code.
- Every part is swappable. Each part (the sandbox runner, language runtimes, storage, notification senders) sits behind a small interface, and each choice in this plan is only the default.
- The host is the main package: sign-in, sessions, users, sharing and storage. Lambdas are the core functionality. UI pages hold only what is unique to each app.
- The interface that UI pages and lambdas use to reach the host is stable. When the host changes inside, no UI page or lambda needs an update, because none is pinned to host internals.
- No app is tied to the main host: each can be packed to run by itself in Docker (see [Running an app without the host](15-backups-and-exports.md#running-an-app-without-the-host)).
- Status: [step 1](steps/1.md) and [step 2](steps/2.md) are built. The sandbox is not, but running and building lambdas in Firecracker has been tested on the first machine (see [Sandbox](18-sandbox.md#firecracker-in-docker)).
- **Rollout**: the host is built together with two small new apps, TodoBoard and VideoToSlides, and the plan is corrected after every step. The existing apps are converted only once it is ready (see [Build order](26-build-order-and-later.md#build-order)).

### Building blocks

Each piece is isolated, so it can be reused.

- **Lambda**: stands alone. It does not know which pages or apps use it.
- **UI page**: stands alone. It happens to call some lambdas.
- **App**: a name, an icon, a slug (its place in the host’s address, such as `/todo`), an address of its own if the owner wants one, and a list of pages and lambdas. It is set up once, owns nothing and runs nothing by itself. The same page or lambda can be in several apps.
- **Public site**: frozen files that a lambda builds and anyone can open, at an address of its own. It belongs to an app (see [Public sites](21-outside-services.md#public-sites)).
- **Collection**: a named set of docs and files, such as all the cards in a todo app. It stands alone too, so several apps can use the same data (see [Collections and queries](09-data.md#collections-and-queries)).
- **Dataset**: a large read-only set of files that a lambda builds and many lambdas share, such as road maps or a search index (see [Datasets](09-data.md#datasets)).
- **Instance**: one set of people with their own walled-off data, such as a lab or a family. The same app can serve several, and none sees another’s data, unless the owner [links two of them](07-people-and-permissions.md#linked-instances) (see [People and permissions](07-people-and-permissions.md#instances-and-groups)).
