# Routes and UI pages

## Routes and names

Every lambda gets a UUID that never changes, and the folder path is a readable alias on top. Renames do not break anything, because an old alias keeps working.

- The alias defaults to the folder path, starting with the repo’s name on the host, such as `tools/lambdas/add-card`. A `config.yaml` can override it.
- **Repo names**: each repo has a name on the host, which defaults to its own name and must be unique. If two users both add a repo called `tools`, the second is asked to pick another name. The name belongs to the repo, not to its owner, so passing a repo to someone else changes no alias.
- Names can repeat, but aliases cannot. A clash can come from an override, or from a new folder at a path that is still reserved as an old alias.
- A clash made by hand gives a warning at creation and is blocked. A clash found during an automatic import does not stop the import: the new lambda works by its UUID but gets no alias, and the owner is told to pick one or release the old one.
- **Renames**: the host stores the UUID with the folder path. When a folder disappears and another appears in the same commit, Git's rename detection matches them, and the lambda keeps its UUID and data. If there is no clear match, the new folder is a new lambda, and the owner can link it to the old one on the host.
- **Old aliases**: after a rename, the old alias still points to the same UUID. It stays reserved, so nothing else can take it, until the owner releases it.
- Custom URLs: a user can set a custom path for an app, a UI page or a lambda, and the owner can add a custom domain for one. The UUID still works, and clashes are blocked the same way.
- **Domains**: the owner sets the host’s base domain in the top-level config.yaml, and no domain is hard-coded. Apps live under subdomains of the base domain by default and share one sign-in. An app can also have its own domain, with one of three modes set per app:
  - **hop** (default): the app stays on its own domain, and sign-in goes through the host with a quick redirect.
  - **forward**: the domain sends people to the app’s subdomain on the base domain.
  - **separate**: the app stays on its own domain, with its own sign-in link and session there. The user record is still the host’s.
- Signing out everywhere, or revoking a device or user on the host, also ends the sessions on every custom domain.
- **Adding a custom domain**: the owner adds the domain to their Cloudflare account and points it at the tunnel. The host shows what to enter, and the domain goes live once a test request for it reaches the host. Only the owner can do this, so nobody can claim a domain that is not theirs.

### Page addresses

An app has one address, and each of its pages is a path on it. The rest of the path says what the page is showing, so every view has its own link:

`todo.example.com/reports/item-asdf/<uuid>/`

- **Clean paths only.** The address never uses `?` or `#` to say what is on screen. The one exception is a view link to an end-to-end doc for someone with no account: its key goes after the `#`, because browsers never send that part to the host (see [Modes](05-data-and-encryption.md#access-modes)).
- **Any address can be shared.** The link gives no access by itself. Someone signed in with the right permission sees the same view. Someone signed out signs in first and then lands on that address. Anyone else gets a no-access page, which is the same whether or not the item exists.
- **Finding the page**: the host picks the page with the longest matching path. If the rest of the path names a file in that page's folder, it serves the file. If not, it serves `index.html`, and the client library hands the page the rest of the path.
- **The ID decides.** The readable part (`item-asdf`) is only for people, so a link still works after the item is renamed. The host can see paths, so for an end-to-end doc the address holds only the ID, never its title.
- **Page files on deep paths**: the host adds a `<base>` tag to `index.html` as it serves it, so `style.css` still loads from the page's own folder. The page does not need to know which path it was given.
- `/_host/` is reserved on every address for the client library, the session endpoint and the app’s Claude connector.
- A page that is in no app still opens at its own address, made from its UUID.

## Reaching the host

All traffic reaches the host through a Cloudflare tunnel, always. Cloudflare holds the certificates and ends HTTPS, and the tunnel passes each request to the host as plain HTTP on the same machine. The host has no certificate code at all.

- **One wildcard**: `*.<base domain>` points to the tunnel once. Each new app’s address then works right away, with nothing to add in Cloudflare. A name that should go somewhere else needs its own rule above the wildcard in the tunnel, because [the first match wins](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/configure-tunnels/local-management/configuration-file/).
- **One level deep**: an app’s address is one level below the base domain (`todo.example.com`, never `a.todo.example.com`), because [Cloudflare’s standard certificate covers only that](https://developers.cloudflare.com/ssl/edge-certificates/universal-ssl/limitations/). So the base domain is a whole domain, not a subdomain.
- **Only the tunnel can connect**: the host listens only on its own machine (127.0.0.1), never on the network.
- **Visitor addresses**: every request seems to come from the tunnel, so the host reads the visitor’s real address from the `CF-Connecting-IP` header, and accepts that header only from the tunnel. Rate limits and sign-in guessing limits use it.
- **Cookies stay Secure**: the browser always sees HTTPS, even though the host receives plain HTTP.

The tunnel sets two limits that the host works within. Both are settings in the top-level `config.yaml`, in case Cloudflare changes them.

| Cloudflare’s limit | What the host does |
| --- | --- |
| [100 MB per request](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/4xx-client-error/error-413/) on the Free and Pro plans | Uploads go in small pieces, 8 MB each by default |
| [125 seconds](https://developers.cloudflare.com/fundamentals/reference/connection-limits/) for an answer | A call that waits for its result gets 100 seconds at most. Anything longer is a job (see [Long jobs](07-calls-and-contract.md#long-jobs)). Streams send a small heartbeat every 20 seconds, so they never look idle |

## UI pages

A UI page is HTML the host serves at a URL. It calls the functions and connects to the right data.

- The host gives each page a small client library that knows which docs the page uses.
- End-to-end docs are decrypted only in the browser, inside the host’s key frame (below).
- Each app gets its own address, so a page in one app cannot read the key of a different app. Pages in the same app share that address and are not isolated from each other: the host treats them as one page, with their permissions combined. A page that needs to be walled off goes in an app of its own.
- **Key frame**: browser storage is separate for each address, so pages cannot share a device key directly. The client library loads a hidden frame from a fixed host address, and only that frame holds the device, user and group keys. A page asks the frame to open or seal a doc and gets the contents back, never a key. The frame checks the page’s address and its permissions first. When a lambda call needs a doc key, the frame makes the call itself.
- **Key frame on a custom domain**: browsers give the frame separate storage there, so it counts as a new device. The sign-in redirect through the host approves it and wraps the user’s keys for it. In separate mode, the user approves it from an existing device.

* UI pages live under `pages/`, decoupled from lambdas. A page's `config.yaml` lists the lambdas it calls and the doc and file collections it uses, each as read or read and write.

- No build steps. The host serves page files as they are, apart from the one `<base>` tag (see [Page addresses](#page-addresses)), and does no transpiling. If the browser runs it, it runs.
- Encryption of uploads happens in the host’s key frame in the browser, following the doc’s mode (end-to-end or host-readable). The page does not pick a crypto library.
- The host serves the client library at a fixed path, so every page gets its fixes with no change to the page.
