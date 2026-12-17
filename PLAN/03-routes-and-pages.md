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

### App addresses

The host does not manage domains. The owner adds a route for a domain or subdomain to the Cloudflare tunnel by hand, then adds that address to an app.

- An app can have more than one address, and each one shows the same app. An address belongs to one app only.
- The host reads the address of each request and serves the app that lists it. An address that no app lists gets a plain not-found page.
- The host has one address of its own, for its main screens, sign-in and the key frame. The owner adds its route the same way and writes it in the host’s `config.yaml`.
- One sign-in covers every app, whatever its address (see [Sign-in and session keys](04-sign-in-and-threats.md#sign-in-and-session-keys)).

### Page addresses

Each page of an app is a path on the app’s address. The rest of the path says what the page is showing, so every view has its own link:

`todo.example.com/reports/item-asdf/<uuid>/`

- **Clean paths only.** The address never uses `?` or `#` to say what is on screen. The one exception is a view link to an end-to-end doc for someone with no account: its key goes after the `#`, because browsers never send that part to the host (see [Modes](08-access-and-sharing.md#access-modes)).
- **Which instance**: an app that more than one instance has needs to know which one a link is for. A plain address, such as the one above, means the first instance in the app’s list. Any other is named at the start of the path by its short name: `todo.example.com/~family/reports/...`. Reloading or sharing a page therefore never lands in the wrong one, and two tabs can show two instances. The bare address with no path opens the one the person used last, or the first one in the list that they are in. The client library reads this part and adds it to the links it makes, so a page never handles it.
- **Any link can be shared.** The link gives no access by itself. Someone signed in with the right permission sees the same view. Someone signed out signs in first and then lands on that address. Anyone else gets a no-access page, which is the same whether or not the item exists.
- **Finding the page**: the host takes off the instance’s name, if there is one, and picks the page with the longest matching path. If the rest of the path names a file in that page's folder, it serves the file. If not, it serves `index.html`, and the client library hands the page the rest of the path.
- **The ID decides.** The readable part (`item-asdf`) is only for people, so a link still works after the item is renamed. The host can see paths, so for an end-to-end doc the address holds only the ID, never its title.
- **Page files on deep paths**: the host adds a `<base>` tag to `index.html` as it serves it, so `style.css` still loads from the page's own folder. The page does not need to know which path it was given.
- `/_host/` is reserved on every address for the client library, the session endpoint, view links and send links (such as `/_host/view/<link ID>`), and the app’s Claude connector. A page’s path cannot start with `/~` either.
- A page opens only through an app. An app can hold just one page.

## Reaching the host

All traffic reaches the host through a Cloudflare tunnel, always. The owner sets up its routes by hand (see [App addresses](#app-addresses)). Cloudflare holds the certificates and ends HTTPS, and the tunnel passes each request to the host as plain HTTP on the same machine. The host has no code for domains or certificates.

- **Only the tunnel can connect**: the host is reachable only on its own machine (127.0.0.1), never on the network. In Docker it also gets a Docker network of its own. The live apps share one, and there any of them could connect to the host directly and skip the tunnel.
- **Visitor addresses**: every request seems to come from the tunnel, so the host reads the visitor’s real address from the `CF-Connecting-IP` header, and accepts that header only from the tunnel. In Docker, the tunnel’s requests arrive from the gateway address of the host’s own Docker network. Rate limits and sign-in guessing limits use it.
- **Cookies stay Secure**: the browser always sees HTTPS, even though the host receives plain HTTP.

- **Cloudflare keeps no copies**: by default it [caches files by their extension](https://developers.cloudflare.com/cache/concepts/default-cache-behavior/), so it could hand a page’s `app.js` to someone who is signed out. The host marks every answer `Cache-Control: private`, with `no-cache` for page files and `no-store` for everything else. Only the browser keeps page files, and it checks with the host before using them again.

The tunnel sets two limits that the host works within. Both are settings in the host’s `config.yaml`, in case Cloudflare changes them.

| Cloudflare’s limit | What the host does |
| --- | --- |
| [100 MB per request](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/4xx-client-error/error-413/) on the Free and Pro plans | Uploads go in small pieces, 8 MB each by default |
| [125 seconds](https://developers.cloudflare.com/fundamentals/reference/connection-limits/) for an answer | A call that waits for its result gets 100 seconds at most. Anything longer is a job (see [Long jobs](10-calls-and-jobs.md#long-jobs)). Streams send a small heartbeat every 20 seconds, so they never look idle |

## UI pages

A UI page is HTML the host serves at a URL. It calls the functions and connects to the right data.

- The host gives each page a small client library that knows which docs the page uses.
- End-to-end docs are decrypted only in the browser, inside the host’s key frame (below).
- An address belongs to one app, so a page in one app cannot read the key of a different app. Pages in the same app share its addresses and are not isolated from each other: the host treats them as one page, with their permissions combined. A page that needs to be walled off goes in an app of its own.
- **Key frame**: browser storage is separate for each address, so pages cannot share a device key directly. The client library loads a hidden frame from the host’s own address, and only that frame holds the device, user and group keys. A page asks the frame to open or seal a doc and gets the contents back, never a key. The frame checks the page’s address and its permissions first. When a lambda call needs a doc key, the frame makes the call itself.
- **Key frame on a different domain**: when an app’s domain is not the host’s, browsers give the frame separate storage there, so it counts as a new device. The sign-in redirect through the host approves it and wraps the user’s keys for it. The frame first gives its public key straight to the host, together with the session key, and the redirect carries only a one-time number for it. The host takes a key only from its own frame, which it can tell by the browser’s Origin header, and accepts the number only from the same person’s session. So neither the page nor a link from somewhere else can put a different key in its place. Safari [deletes that separate storage when it quits](https://webkit.org/tracking-prevention/), so the client library notices that the keys are gone and repeats the redirect, with nothing to click. The frame’s entry on the device list has an end date, which each redirect renews, so old entries stop counting by themselves.

* UI pages live under `pages/`, decoupled from lambdas. A page's `config.yaml` lists the lambdas it calls and the doc and file collections it uses, each as read or read and write.

- No build steps. The host serves page files as they are, apart from the one `<base>` tag (see [Page addresses](#page-addresses)), and does no transpiling. If the browser runs it, it runs, with two exceptions that keep injected code out. Scripts go in files of their own, because the browser is told to block inline scripts and `eval`, and the host points these out when it imports a page. WebAssembly works once the page’s `config.yaml` says `wasm: true`.
- Encryption of uploads happens in the host’s key frame in the browser, following the doc’s mode (end-to-end or host-readable). The page does not pick a crypto library.
- **Other sites**: a page can load things only from its own address, and the browser enforces it (CSP). Map tiles, outside fonts or another site’s API need that host listed under `allowed_hosts` in the page’s `config.yaml`. This covers images, media, fonts, styles and requests. Scripts are never loaded from another site, because such a script could act as the page, so a library goes in the page’s own folder.
- The host serves the client library at a fixed path, so every page gets its fixes with no change to the page.
