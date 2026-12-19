# Routes and UI pages

## Routes and names

Every lambda gets a UUID that never changes, and the folder path is a readable alias on top. Renames do not break anything, because an old alias keeps working.

- The alias defaults to the folder path, starting with the repo’s name on the host, such as `tools/lambdas/add-card`. A `config.yaml` can override it.
- **Repo names**: each repo has a name on the host, which defaults to its own name and must be unique. If the name is taken, the owner picks another.
- **Inside one repo**: a page or lambda names another one in its own repo by the short form, such as `lambdas/add-card`. That always means the same repo, so its name on the host can change and nothing breaks. The full alias is for something in another repo.
- Names can repeat, but aliases cannot. A clash can come from an override, or from a new folder at a path that is still reserved as an old alias.
- A clash made by hand gives a warning at creation and is blocked. A clash found during an automatic import does not stop the import: the new lambda works by its UUID but gets no alias, and the owner is told to pick one or release the old one.
- **Renames**: the host stores the UUID with the folder path. When a folder disappears and another appears in the same commit, Git's rename detection matches them, and the lambda keeps its UUID and data. If there is no clear match, the new folder is a new lambda, and the owner can link it to the old one on the host.
- **Old aliases**: after a rename, the old alias still points to the same UUID. It stays reserved, so nothing else can take it, until the owner releases it.

### One address

The host and every app share one address. The owner adds one route to the Cloudflare tunnel by hand, writes that address in the host’s `config.yaml`, and never has to add another. Everything opens from there, with one sign-in.

| Path | What it shows |
| --- | --- |
| `/` | The home screen, with the apps the person can open |
| `/todo/...` | The app with the slug `todo` |
| `/_host/...` | Everything else of the host’s: its other screens, sign-in, the API, page files, view links, send links, webhooks and Claude connectors |

- **Slug**: each app has one, made from its name, so `Todo` becomes `todo`. It uses lowercase letters, numbers and dashes, so it can never clash with `/_host`. No two apps can have the same one.
- **Changing a slug**: the old one keeps working and stays reserved until the owner releases it, like an old alias.
- A slug that no app has gets the same no-access page as an app the person may not open.

### Page addresses

Each page of an app is a path after the app’s slug. The rest of the path says what the page is showing, so every view has its own link:

`lambda.example.com/todo/reports/item-asdf/<uuid>/`

- **Clean paths only.** The address never uses `?` or `#` to say what is on screen. The one exception is a view link to an end-to-end doc for someone with no account: its key goes after the `#`, because browsers never send that part to the host. Only the shell reads it, never the page (see [Modes](08-access-and-sharing.md#access-modes)).
- **Which instance**: an app that more than one instance has needs to know which one a link is for. A plain address, such as the one above, means the first instance in the app’s list. Any other is named right after the slug by its short name: `/todo/~family/reports/...`. Reloading or sharing a page therefore never lands in the wrong one, and two tabs can show two instances. The slug alone, `/todo`, opens the one the person used last, or the first one in the list that they are in. The client library reads this part and adds it to the links it makes, so a page never handles it.
- **Any link can be shared.** The link gives no access by itself. Someone signed in with the right permission sees the same view. Someone signed out signs in first and then lands on that address. Anyone else gets a no-access page, which is the same whether or not the item exists.
- **Finding the page**: the host takes off the slug and the instance’s name, if there is one, and picks the page with the longest matching path. The client library hands the page the rest of the path. When the page moves to another view, it tells the library, and the address changes to match. Back and forward hand the page the earlier path.
- **The ID decides.** The readable part (`item-asdf`) is only for people, so a link still works after the item is renamed. The host can see paths, so for an end-to-end doc the address holds only the ID, never its title.
- **Page files** do not load from these paths. They have an address of their own (see [The shell](#the-shell)), so `style.css` always loads from the page’s own folder, and the page does not need to know which path it was given.
- A page’s path cannot start with `/~`.
- A page opens only through an app. An app can hold just one page.

## Reaching the host

All traffic reaches the host through a Cloudflare tunnel, always. It needs one route, which the owner adds by hand (see [One address](#one-address)). Cloudflare holds the certificates and ends HTTPS, and the tunnel passes each request to the host as plain HTTP on the same machine. The host has no code for domains or certificates.

- **Only the tunnel can connect**: the host is reachable only on its own machine (127.0.0.1), never on the network. In Docker it also gets a Docker network of its own. The live apps share one, and there any of them could connect to the host directly and skip the tunnel.
- **Visitor addresses**: every request seems to come from the tunnel, so the host reads the visitor’s real address from the `CF-Connecting-IP` header, and accepts that header only from the tunnel. In Docker, the tunnel’s requests arrive from the gateway address of the host’s own Docker network. Rate limits and sign-in guessing limits use it.
- **Cookies stay Secure**: the browser always sees HTTPS, even though the host receives plain HTTP.

- **Cloudflare keeps no copies**: by default it [caches files by their extension](https://developers.cloudflare.com/cache/concepts/default-cache-behavior/), so it could hand a page’s `app.js` to someone who is signed out. The host marks every answer `Cache-Control: private`, with `no-cache` for page files and `no-store` for everything else. Only the browser keeps page files, and it checks with the host before using them again. The one exception is the sealed copy the shell keeps for [working offline](20-offline.md#working-offline).

The tunnel sets two limits that the host works within. Both are settings in the host’s `config.yaml`, in case Cloudflare changes them.

| Cloudflare’s limit | What the host does |
| --- | --- |
| [100 MB per request](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/4xx-client-error/error-413/) on the Free and Pro plans | Uploads go in small pieces, 8 MB each by default |
| [125 seconds](https://developers.cloudflare.com/fundamentals/reference/connection-limits/) for an answer | A call that waits for its result gets 100 seconds at most. Anything longer is a job (see [Long jobs](10-calls-and-jobs.md#long-jobs)). Streams send a small heartbeat every 20 seconds, so they never look idle |

## UI pages

A UI page is HTML the host serves inside its own shell. It calls the functions and connects to the right data.

### The shell

Browsers keep sites apart by their address. With one address, they would treat every app as the same site, and any page could read another app’s saved data or the person’s encryption keys. So an app’s page is never the site itself. The host’s own page, the **shell**, is what opens at every address, and the app’s page runs inside it in a locked frame.

- **The shell** is host code only. It holds the sign-in, the session key, and the device, user and group keys. It shows the right page for the path, keeps the address up to date, and makes the page’s calls.
- **The bar**: the shell shows back, forward, undo, redo, History, unread notifications and whether the page is offline. A page can hide it and draw its own buttons (see [Back and forward](19-undo-and-history.md#back-and-forward)).
- **Service worker**: the shell has one, for opening with no connection and for notifications to the device. It runs only host code, and no page can reach it (see [Offline](20-offline.md)).
- **The locked frame** (a sandboxed iframe without `allow-same-origin`) gives the page a throwaway identity. It has no cookies and no saved data, and it cannot see the shell, another page or another app.
- **How they talk**: the shell gives the page one private channel, and the client library uses it for every verb. A page never holds a key of any kind. It asks the shell to open or seal a doc and gets the contents back. The shell checks the page’s permissions first. When a lambda call needs a doc key, the shell makes the call itself.
- **Every page is walled off**, from pages in the same app too. Each gets only what its own `config.yaml` lists.
- **Page files** load from `/_host/files/<secret>/`, because a locked frame sends no cookie. The secret is made for one session and one page, stays the same so the browser can reuse the files, and stops when the session ends or the person can no longer open the app. It gives the page’s own files and nothing else, never any data.
- **Opened directly**, a page file is locked as well, because the host sends the same lock as a header (`Content-Security-Policy: sandbox`) with every one.
- **Nobody else can frame the host**: the shell and the host’s screens refuse to load inside any other page.

Tested on Dec 19, 2026 in Chrome 159, Firefox 114 and the engine of Safari 27.2, on a Mac, with a small test server. In all three the page could not read the shell’s storage, page or cookies, and could not use the session endpoint or read another app’s page. Its own files, styles and modules loaded, and the address followed its views. Two things came out of it:

- The page policy (CSP) has to name the host’s address in full. Safari does not load a locked page’s files when the policy only says `'self'`.
- Page files need the header `Access-Control-Allow-Origin: *`, or scripts that import other scripts do not load.

Not tested yet: a real iPhone, and the camera, location and other browser features inside the frame.

### What a page has to do differently

- **Saving on the device**: `localStorage`, IndexedDB, cookies and service workers do not work in a locked frame. The client library has a verb to remember small things on this device, such as an open tab, kept apart for each app, instance and person. Everything else is a doc.
- **Workers**: a page cannot start a background worker straight from a file. The client library starts it from the file’s contents, which works in all three browsers.
- **Camera, microphone, location and the like**: a browser remembers a yes for the whole address, so for every app at once. The shell therefore passes on only what the page lists under `browser` in its `config.yaml`.
- **Other sites** see requests from the page as coming from no site (`null`). A service that answers only sites it knows has to be called from a lambda.
- **Pictures and videos in docs**: the library hands the page the contents. For a large host-readable file it can give an address under `/_host/files/` instead, which works for that one file and session.

### Rules for pages

- The host gives each page a small client library that knows which docs the page uses. It is served at a fixed path, so every page gets its fixes with no change to the page.
- UI pages live under `pages/`, decoupled from lambdas. A page’s `config.yaml` lists the lambdas it calls and the doc and file collections it uses, each as read or read and write.
- No build steps. The host serves page files exactly as they are and does no transpiling. If the browser runs it in a locked frame, it runs, with two exceptions that keep injected code out. Scripts go in files of their own, because the browser is told to block inline scripts and `eval`, and the host points these out when it imports a page. WebAssembly works once the page’s `config.yaml` says `wasm: true`.
- End-to-end docs are decrypted, and uploads encrypted, only in the browser, inside the shell, following the doc’s mode (end-to-end or host-readable). The page does not pick a crypto library.
- **Other sites**: a page can load things only from its own folder, and the browser enforces it (CSP). Map tiles, outside fonts or another site’s API need that host listed under `allowed_hosts` in the page’s `config.yaml`. This covers images, media, fonts, styles and requests. Scripts are never loaded from another site, because such a script could act as the page, so a library goes in the page’s own folder.
