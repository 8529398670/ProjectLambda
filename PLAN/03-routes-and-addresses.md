# Routes and addresses

## Routes and names

Every lambda gets a UUID that never changes, and the folder path is a readable alias on top. Renames do not break anything, because an old alias keeps working until something new takes it.

- The alias defaults to the folder path, starting with the repo’s name on the host, such as `tools/lambdas/add-card`. A `config.yaml` can override it, with another name in the same repo. So no repo can take a name from another one.
- **Repo names**: each repo has a name on the host, which defaults to its own name and must be unique. If the name is taken, the owner picks another.
- **Inside one repo**: a page or lambda names another one in its own repo by the short form, such as `lambdas/add-card`. That always means the same repo, so its name on the host can change and nothing breaks. The full alias is for something in another repo.
- Names can repeat, but aliases cannot. A folder always gets the alias of its own path, also if another one had that from an override or from before a rename.
- An override that clashes with a name in use does not stop an import: that lambda works by its UUID but gets no alias, and the owner is told to pick another one.
- **Renames**: the host stores the UUID with the folder path. When a folder disappears and another appears in the same commit, Git's rename detection matches them, and the lambda keeps its UUID and data. If there is no clear match, the new folder is a new lambda, and the owner can link it to the old one on the host.
- **Old aliases**: after a rename, the old alias still points to the same UUID, until there is a new folder at that path. Then the alias is the new folder’s, because that is what whoever lists it now means.

### One address

The host and every app share one address, the **main address**. The owner adds one route to the Cloudflare tunnel by hand, writes that address in the host’s `config.yaml`, and never has to add another. Everything opens from there, with one sign-in. An app can also have [an address of its own](#an-apps-own-address), which is optional.

| Path | What it shows |
| --- | --- |
| `/` | The home screen, with the apps the person can open |
| `/todo/...` | The app with the slug `todo` |
| `/_host/...` | Everything else of the host’s: its other screens, sign-in, the API, page files, view links, send links, webhooks and Claude connectors |

- **Slug**: each app has one, made from its name, so `Todo` becomes `todo`. It uses lowercase letters, numbers and dashes, so it can never clash with `/_host`. No two apps can have the same one.
- **Changing a slug**: the old one keeps working and stays reserved until the owner releases it.
- A slug that no app has gets the same no-access page as an app the person may not open.

### An app’s own address

Any app can have its own address, on the same domain as the host or on another one. The app, its data and its people stay the same. Only the address differs:

| | At the main address | At its own address |
| --- | --- | --- |
| The app | `lambda.example.com/todo` | `todo.example.org` |
| A view | `lambda.example.com/todo/reports/<uuid>` | `todo.example.org/reports/<uuid>` |
| Another instance | `lambda.example.com/todo/~family` | `todo.example.org/~family` |
| Signing in | Once | By itself, from the main address, or with [a link for that app alone](06-sign-in.md#at-an-apps-own-address) |

- **Setting it up**: the owner adds a route for the new address to the tunnel by hand, to the same port, and writes `address` in the app’s `config.yaml`. The host still handles no domains: it compares the address a request came to with the ones it was given, and answers any other with a plain 404.
- **One place for each app**: an app with its own address opens only there. `/todo/...` at the main address leads to the same view at the new one, so old links keep working. The shell does that after it has asked the host, so someone who may not open the app gets the usual no-access page and does not learn the address.
- **What is there**: the app at `/`, and under `/_host/` only what the shell needs to show it. The home screen, My account, setup, passkeys, the API for scripts and Claude connectors stay at the main address, and the bar’s links lead there.
- **Nothing changes for pages.** They run in the same [locked frame](04-ui-pages.md#the-shell), and the client library hands them the same views at either address. The frame stays as strict, because the shell at the app’s address holds keys too.
- **The slug stays**, for links to the main address, the connector and commands.
- **Links to the app** that the host makes, such as in notifications, view links and send links, use its own address. A view link or send link opens where it was made, also if the app gets an address of its own later.
- **Changing or removing it** ends the sign-ins at the old address, which then gets a 404. Without one, the app opens at its slug again.

### Public addresses

A [public site](21-outside-services.md#public-sites) has an address of its own, which is never the main address or an app’s. Its route in the tunnel leads to the port of the site server and not to the host. [Public endpoints](21-outside-services.md#public-endpoints) are at the same address, under `/_live/`, with a route to the host’s port. There the host answers only the paths of the endpoints, never the shell, sign-in or anything under `/_host/`.

### Page addresses

Each page of an app is a path after the app’s slug. The rest of the path says what the page is showing, so every view has its own link:

`lambda.example.com/todo/reports/item-asdf/<uuid>/`

- **Clean paths only.** The address never uses `?` or `#` to say what is on screen. The `#` is only for the secret part of a link, such as a sign-in link or a view link, because browsers never send that part to the host or to Cloudflare. Only the shell reads it, never the page (see [The sealed connection](10-encryption.md#the-sealed-connection)).
- **Which instance**: an app that more than one instance has needs to know which one a link is for. A plain address, such as the one above, means the first instance in the app’s list. Any other is named right after the slug by its short name: `/todo/~family/reports/...`. Reloading or sharing a page therefore never lands in the wrong one, and two tabs can show two instances. The slug alone, `/todo`, opens the one the person used last, or the first one in the list that they are in. The client library reads this part and adds it to the links it makes, so a page never handles it.
- **Which account**: a link never says which of the [owner’s own accounts](07-people-and-permissions.md#the-owners-own-accounts) it was made in. The shell works that out.
- **Any link can be shared.** The link gives no access by itself. Someone signed in with the right permission sees the same view. Someone signed out signs in first and then lands on that address. Anyone else gets a no-access page, which is the same whether or not the item exists. It has a button to [ask for access](08-everyday-management.md#asking-for-access), which gives nothing away either.
- **Finding the page**: the host takes off the slug and the instance’s name, if there is one, and picks the page with the longest matching path. The client library hands the page the rest of the path. When the page moves to another view, it tells the library, and the address changes to match. Back and forward hand the page the earlier path.
- **The ID decides.** The readable part (`item-asdf`) is only for people, so a link still works after the item is renamed. The host can see paths, so for an end-to-end doc the address holds only the ID, never its title.
- **Page files** do not load from these paths. They have an address of their own (see [The shell](04-ui-pages.md#the-shell)), so `style.css` always loads from the page’s own folder, and the page does not need to know which path it was given.
- A page’s path cannot start with `/~`.
- A page opens only through an app. An app can hold just one page.

## Reaching the host

All traffic reaches the host through a Cloudflare tunnel, always. It needs one route, which the owner adds by hand (see [One address](#one-address)), and one more for each app with [its own address](#an-apps-own-address). [Public addresses](#public-addresses) need routes too. Cloudflare holds the certificates and ends HTTPS, and the tunnel passes each request to the host as plain HTTP on the same machine. The host has no code for domains or certificates.

- **Only the tunnel can connect**: the host is reachable only on its own machine (127.0.0.1), never on the network. In Docker it also gets a Docker network of its own. The live apps share one, and there any of them could connect to the host directly and skip the tunnel.
- **Visitor addresses**: every request seems to come from the tunnel, so the host reads the visitor’s real address from the `CF-Connecting-IP` header, and accepts that header only from the tunnel. In Docker, the tunnel’s requests arrive from the gateway address of the host’s own Docker network. Rate limits and sign-in guessing limits use it.
- **Sealed inside**: what the shell and the host send each other is sealed once more, so Cloudflare carries it but cannot read it (see [The sealed connection](10-encryption.md#the-sealed-connection)).
- **Cookies stay Secure**: the browser always sees HTTPS, even though the host receives plain HTTP.

- **Cloudflare keeps no copies**: by default it [caches files by their extension](https://developers.cloudflare.com/cache/concepts/default-cache-behavior/), so it could hand a page’s `app.js` to someone who is signed out. The host marks every answer `Cache-Control: private`, with `no-cache` for page files, the client library and the shell’s own scripts and styles, and `no-store` for everything else. `no-transform` on all of them asks it not to change them either. Only the browser keeps those files, and it checks with the host before using them again. The one exception is the sealed copy the shell keeps for [working offline](13-offline.md#working-offline). The files of a [public site](21-outside-services.md#the-site-server) are checked in the same way, so a page that is taken down is gone at once.

The tunnel sets two limits that the host works within. Both are settings in the host’s `config.yaml`, in case Cloudflare changes them.

| Cloudflare’s limit | What the host does |
| --- | --- |
| [100 MB per request](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/4xx-client-error/error-413/) on the Free and Pro plans | Uploads go in small pieces, 8 MB each by default |
| [125 seconds](https://developers.cloudflare.com/fundamentals/reference/connection-limits/) for an answer | A call that waits for its result gets 100 seconds at most. Anything longer is a job (see [Long jobs](17-calls-and-jobs.md#long-jobs)). Streams send a small heartbeat every 20 seconds, so they never look idle |
