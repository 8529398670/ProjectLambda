# UI pages

A UI page is HTML the host serves inside its own shell. It calls the functions and connects to the right data.

## The shell

Browsers keep sites apart by their address. At one address, they would treat every app as the same site, and any page could read another app’s saved data or the person’s encryption keys. So an app’s page is never the site itself. The host’s own page, the **shell**, is what opens at every address, and the app’s page runs inside it in a locked frame.

- **The shell** is host code only. It holds the sign-in, the session key, and the device, user and group keys. It shows the right page for the path, keeps the address up to date, and makes the page’s calls.
- **Sealed to the host**: everything the shell sends for a page, and every answer, goes through the [sealed connection](10-encryption.md#the-sealed-connection). A page does nothing for this.
- **The bar**: the shell shows back, forward, undo, redo, History, unread notifications, how many things [need attention](08-everyday-management.md#needs-attention), and whether the page is offline. Its menu has [Report a problem](08-everyday-management.md#reporting-a-problem). A page can hide it and draw its own buttons (see [Back and forward](12-undo-and-history.md#back-and-forward)).
- **Service worker**: the shell has one, for opening with no connection and for notifications to the device. It runs only host code, and no page can reach it (see [Offline](13-offline.md)).
- **The locked frame** (a sandboxed iframe with only `allow-scripts`, `allow-forms` and `allow-modals`, and never `allow-same-origin`) gives the page a throwaway identity. It has no cookies and no saved data, and it cannot see the shell, another page or another app.
- **How they talk**: the shell gives the page one private channel, and the client library uses it for every verb. A page never holds a key of any kind. It asks the shell to open or seal a doc and gets the contents back. The shell checks the page’s permissions first. When a lambda call needs a doc key, the shell makes the call itself.
- **It cannot leave**: the shell’s own policy (`frame-src`) names only the address that the shell itself was opened at. A script in the page therefore cannot send the frame to another site, to carry data out in the address or to show a false page under the host’s bar.
- **Every page is walled off**, from pages in the same app too. Each gets only what its own `config.yaml` lists.
- **Page files** load from `/_host/files/<secret>/`, because a locked frame sends no cookie. The secret is made for one session and one page, stays the same so the browser can reuse the files, and stops when the session ends or the person can no longer open the app. It gives the page’s own files and nothing else, never any data.
- **Opened directly**, a page file is locked as well, because the host sends the same lock, with the same three permissions, as a header (`Content-Security-Policy: sandbox`) with every one.
- **Nobody else can frame the host**: the shell and the host’s screens refuse to load inside any other page.

Tested on Dec 19, 2026 in Chrome 159, Firefox 114 and the engine of Safari 27.2, on a Mac, with a small test server. In all three the page could not read the shell’s storage, page or cookies, and could not use the session endpoint or read another app’s page. Its own files, styles and modules loaded, and the address followed its views. Two things came out of it:

- The page policy (CSP) has to name the address in full. Safari does not load a locked page’s files when the policy only says `'self'`.
- Page files need the header `Access-Control-Allow-Origin: *`, or scripts that import other scripts do not load.

The template’s header `Cross-Origin-Resource-Policy: same-origin` has to be `cross-origin` on page files and the client library, because a locked page counts as another site (see [Addresses and headers](steps/1.md#addresses-and-headers)).

Browsers differ most in what they allow inside a frame, such as the camera on an iPhone. So the shell does those things itself, outside the frame (see [What the shell does for a page](#what-the-shell-does-for-a-page)), and no page depends on the difference. The same checks are part of the host’s own tests, which run in all three browser engines on every change to the shell.

## What a page has to do differently

- **Saving on the device**: `localStorage`, IndexedDB, cookies and service workers do not work in a locked frame. The client library has a verb to remember small things on this device, such as an open tab, kept apart for each app, instance and person. Everything else is a doc.
- **Workers**: a page cannot start a background worker straight from a file. The client library starts it from the file’s contents, which works in all three browsers.
- **Camera, microphone, location and the like**: a browser remembers a yes for the whole address, so for every app at the main address at once. The shell therefore allows only what the page lists under `browser` in its `config.yaml`.
- **Other sites** see requests from the page as coming from no site (`null`). A service that answers only sites it knows has to be called from a lambda.
- **Pictures and videos in docs**: the library hands the page the contents. For a large host-readable file it can give an address under `/_host/files/` instead, which works for that one file and session.

## What the shell does for a page

A locked frame cannot open a tab, save a file or, in some browsers, use the camera. The shell can, so the page asks it with a verb. Ordinary links and forms need no verb, because the client library catches them.

| The page wants to | What happens |
| --- | --- |
| Open a link to another site | The library catches the click and the shell opens a new tab. The other site learns nothing about the page it came from. Only `http`, `https`, `mailto` and `tel` links open. If the browser blocks the tab, the shell shows the link to tap |
| Open another view or app of the host | The shell goes there in the same tab, or in a new one when the person holds Ctrl or Cmd |
| Send a form | The page’s own script handles it. The page policy (CSP) stops a form from posting anywhere by itself |
| Save a file to the device | The page gives a file ID, or contents it made, and a name. The shell saves it. On an iPhone it opens the share sheet, which has Save to Files |
| Copy, or share with another app | The shell does it. Pasting works in the page as usual |
| Ask something: a message, yes or no, or one line of text | The shell draws the dialog in the person’s theme, and the page waits for the answer. It always shows the app’s name, so a page cannot pass its dialog off as the host’s |
| Print | The browser prints the page’s own frame. If the browser refuses, the shell opens the same view in a tab of its own, locked in the same way, to print from there |
| Take a photo, record sound or video, scan a code, or get the location | The shell shows its own panel over the page and hands back the result. The page has to list it under `browser` |
| Use the camera or microphone live, inside its own screen | The shell passes the permission to the frame. Where the browser refuses, the verb says so with the code `not_in_frame`, and the page uses the panel instead |
| Fill the screen | The shell hides its bar and, where the browser allows it, goes full screen |

- A page can choose a file or take a dropped one without the shell.
- The shell opens a tab, saves, copies or shares only right after the person taps or presses a key, which browsers require too.

## Look, text and shortcuts

The host gives these to every page, so apps look alike and each person sets them once. They come from the webserver template.

- **Theme**: a page that loads the host’s stylesheet, at a fixed path beside the client library, gets the person’s theme: Bootstrap, its icons and the theme’s colors. A page with its own look can skip the stylesheet and still read the colors as CSS variables. The page hears when the theme changes.
- **No flash**: the shell shows the theme’s background until the library says that the page has its colors, for 1 second at most.
- **Text**: all the text of a page goes in a `language.yaml` in its folder, and rewording it needs no change to the code. An element names its text with `data-i18n`, and a script asks the library for it. A text that is missing or empty hides its element. A shared folder can have a `language.yaml` too, and the page’s own wins. It has one language, and nothing secret goes in it, as in any page file.
- **Shortcuts**: a page adds each one with an ID, a name, its default keys and what it does. They all show in one list, opened with `?`, together with the host’s own. A person can change or switch off any of them, and the choice follows them to every device. `Mod` stands for Cmd on a Mac and Ctrl elsewhere.
- **Clashes**: a page’s shortcut cannot take the keys of one of the host’s, such as undo. The library refuses it and says which one has them.
- **Anywhere on the screen**: keys work whether the page or the shell’s bar has the focus, but not while someone is typing in a field.

## Rules for pages

- **No page heading**: a page, and a screen of the shell, starts with its content, never with a heading that names it. The bar or the app’s own menu already does. Headings inside a page, such as on a card, a list or a dialog, are fine, and so is one on a card that stands alone, such as Sign in.
- The host gives each page a small client library that knows which docs the page uses. It is served at a fixed path, so every page gets its fixes with no change to the page.
- UI pages live under `pages/`, decoupled from lambdas. A page’s `config.yaml` lists the lambdas it calls and the doc and file collections it uses, each as read or read and write.
- No build steps. The host serves page files exactly as they are and does no transpiling. If the browser runs it in a locked frame, it runs, with two exceptions that keep injected code out. Scripts go in files of their own, because the browser is told to block inline scripts and `eval`, and the host points these out when it imports a page. WebAssembly works once the page’s `config.yaml` says `wasm: true`.
- End-to-end docs are decrypted, and uploads encrypted, only in the browser, inside the shell, following the doc’s mode (end-to-end or host-readable). The page does not pick a crypto library.
- **Other sites**: a page can load things only from its own folder, which includes the [shared folders](02-functions-and-repos.md#shared-code) it lists, and from the host’s client library. The browser enforces it (CSP), with [one gap](16-threat-model.md). Map tiles, outside fonts or another site’s API need that host listed under `allowed_hosts` in the page’s `config.yaml`. This covers images, media, fonts, styles and requests. Scripts are never loaded from another site, because such a script could act as the page, so a library goes in the page’s own folder or a shared one.
