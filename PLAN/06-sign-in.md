# Sign-in

## Sign-in and session keys

No page of an app is public except through a view link or a send link. A [public site](21-outside-services.md#public-sites) is not a page of an app: it is a set of finished files at an address of its own, with no shell and no sign-in. Signing in works as it does in ProjectPortal: open a link and press **Sign in**. That sets a permanent, secure, HttpOnly cookie, so it is needed once for each browser, until the browser is cleared. Browsers keep any cookie for 400 days at most, so the host renews it while it is in use.

- **One cookie**: the host and every app share one address (see [One address](03-routes-and-addresses.md#one-address)), so one sign-in cookie covers them all. Only an app with an address of its own has its own cookie, and it gets that [by itself](#at-an-apps-own-address).
- It is Secure, HttpOnly and SameSite=Lax, and uses the `__Host-` prefix, so browsers never share it with another site on the same domain or let one overwrite it. Every change needs a CSRF token, as in the webserver spec. Signing out or revoking the session ends it.
- **The cookie alone opens nothing.** Each session is also tied to a key that stays in that browser, and everything the shell sends is sealed to the host (see [The sealed connection](10-encryption.md#the-sealed-connection)). A cookie that Cloudflare or anyone else copied is useless.
- **Session keys**: when a page opens, the shell asks the session endpoint for a short-lived key for it and keeps that key to itself. The page never gets it (see [The shell](04-ui-pages.md#the-shell)).
- The key is scoped to one instance and to only the lambdas and collections in that page’s own `config.yaml`, and never past what the user may do. A lambda it calls can also use the [collections it lists itself](17-calls-and-jobs.md#calls), with the same user’s rights (see [Who can open an app](07-people-and-permissions.md#who-can-open-an-app)). Switching to another instance gives the page a new key.
- Every endpoint that uses the cookie accepts a change only when the browser’s Origin header is the address that the request came to, and the session was made for that address. A page in its locked frame sends `null`, so it cannot use the cookie or ask for a key.
- Injected script could act as the user inside that one page, but there is no cookie or key for it to copy out. It works like a syscall: the page can only ask.
- 2FA (TOTP) and [passkeys](10-encryption.md#data-keys-and-e2ee) are optional. Passwords are off, and the owner can switch them on in the host’s `config.yaml`. A password only signs in, and never opens end-to-end docs. The same file can make 2FA required, for admins or for everyone, and a passkey counts as 2FA.
- Session keys are short-lived (minutes), bound to one page and one session, and die when the session is revoked.
- **View-link keys**: opening a view link trades its ID and secret for a short-lived key with no user behind it. It can only read and watch the doc or the [set of docs](11-access-and-sharing.md#modes) the link is for, through that one page. It cannot call lambdas, unless the person who made the link allowed specific ones; those run with the same read-only access. The shell gets the key again from the link whenever the page is reloaded, so it needs no cookie, and it uses only that key even if the person is signed in.
- **Send-link keys**: opening a send link trades its ID and secret for a short-lived key with no user behind it. It can only add entries to that one drop box, through that one page. It cannot read anything, or call lambdas.
- **Call keys**: the host makes one for each lambda call (see [Calls](17-calls-and-jobs.md#calls)). It ends with the call.
- **Hook, schedule and trigger keys**: the host makes one for each [incoming webhook](21-outside-services.md#incoming-webhooks), [schedule and trigger](17-calls-and-jobs.md#schedules-and-triggers). It never leaves the host.
- **Endpoint keys**: the host makes one for each call to a [public endpoint](21-outside-services.md#public-endpoints), with nobody behind it. It reaches only what the owner ticked for that endpoint, ends with the call, and never leaves the host.
- **Connector keys**: an API key that a person makes to connect Claude to one app, for one instance, or that the owner makes for [everything of theirs](21-outside-services.md#one-connector-for-everything).
- **Client keys**: an API key for a [client outside the host](05-contract.md#clients-outside-the-host), such as a browser extension. The person gives it with a yes on the host’s screen. It is for one app, one instance and one client.
- **Helper keys**: each linked computer has one. It can only collect the jobs, packages and helper updates for the person who linked it, and send back results. Each job brings its own call key (see [Lambdas on your own computer](20-on-your-computer.md)).
- API keys are `<scope>.<id>.<secret>`; the host stores only a hash of the secret. One can be allowed to [open end-to-end docs](10-encryption.md#keys-that-open-end-to-end-docs) while a call runs.
- Sign-in has guessing limits per address and per account.
- People join by an [invite](08-everyday-management.md#inviting-people). An owner who has lost every device gets back in with [a command on the machine](08-everyday-management.md#getting-the-owner-back-in).

## Sign-in links

- **The button**: opening a link only shows whose account it is for and a **Sign in** button. Nothing is used up until someone presses it, so a link preview in a chat app or a mail scanner cannot spend it. Someone who is already signed in is told that they would switch accounts. Invites work the same way.
- **It opens the docs too.** A link made on a signed-in device carries a one-time device key after the `#`, which browsers never send to the host. That key approves the new device, so its end-to-end docs open at once, with no passkey and no second step.
- **On another device of your own**: My account has “Sign in on another device”, which shows the link with Copy, Share and a QR code. It works once, within 30 minutes. The owner’s opens all of [their own accounts](07-people-and-permissions.md#the-owners-own-accounts).
- **For someone else**: a [new sign-in link](08-everyday-management.md#helping-someone-who-is-stuck) from an admin signs the person in, and leaves end-to-end docs shut. A [restore link](10-encryption.md#owner-recovery) from the owner opens them as well.
- **Made by a command or an API key**: it only signs in, because neither has the keys to the docs. A passkey or the recovery key then opens them.
- **Without a link**: a passkey that can hold keys and the recovery key each sign in and open the docs by themselves (see [Getting in](steps/2.md#getting-in)).
- **Treat it like a key.** Whoever opens a link first and presses the button gets the account, and the docs if the link carries them. So links work once and end soon, and each use sends a notification to the person’s other devices.

## At an app’s own address

Browsers keep every address apart, so a sign-in at the main address does not count at [an app’s own address](03-routes-and-addresses.md#an-apps-own-address). There are two ways to be signed in there. Both are always available, with nothing to switch on.

| Way | What the person does | When |
| --- | --- | --- |
| **By itself** (the default) | Nothing. On the first visit in a browser, the address bar goes to the main address and back | Always, unless the browser is opened with a link for the app |
| **A link for the app** | Opens the link and presses **Sign in** | For a browser that should have this one app and nothing else |

**By itself**

1. The shell at the app’s address finds no sign-in. It makes the keys of a new session and a one-time lock, remembers which view was asked for, and goes to the main address with the public halves after the `#`.
2. The shell at the main address signs the person in first, if needed. It asks the host whether that address belongs to an app that the person may open. If not, it shows the usual no-access page and goes nowhere.
3. It makes a **pass**, locks it so that only that browser at the app’s address can open it, and goes back with it after the `#`.
4. The shell at the app’s address opens the pass, uses it, and shows the view that was asked for.

- **No button here**: a pass is made only by a browser that is already signed in, works once and within a minute, and needs the keys from part 1. So a link preview cannot use one up, and a copied one opens nothing.
- **It goes only where the owner said.** The main address sends passes to the addresses in the apps’ `config.yaml` files and to no other.
- **Nobody can push one on you**: the shell takes a pass only if it asked for it itself, in that browser.
- **It never goes in circles.** If the browser comes back without a pass that works, the shell stops and shows a button to sign in at the main address, with the box to paste a link.
- **It belongs to the browser’s sign-in at the main address.** Signing out there, or removing that device, ends it too. My account lists it under that device.

**A link for the app**

- “Sign in on another device” in My account asks what the link should open: everything, or one of the apps that have their own address. It has the same buttons, works once and lasts as long as [any other](#sign-in-links).
- The link opens at the app’s address. That browser is never signed in at the main address. It is listed in My account as a device of its own, with the app’s name, and is removed there.
- An admin can make one for someone else who has an account. Like every link from an admin, it signs in and leaves end-to-end docs shut.

**What such a sign-in opens**, whichever way it was made:

- **That app only.** The host refuses everything else with it: other apps, My account, new links, devices and passes.
- **Only that app’s keys.** It gets the keys for the collections that the app’s pages use, and never the owner key or a whole account key. So it can open that app’s end-to-end docs and sign changes to them.
- **New keys**: after a device is removed, accounts get new keys. An app’s address then fetches a new pass by itself. A browser that came in with a link for the app needs a new link before it can open docs again.
- **Passkeys and the recovery key** work only at the main address, because browsers tie a passkey to one address.
- **Signing out**: what an app’s address has saved on the device is sealed, and is deleted the next time that address is opened, because one address cannot reach what another has saved.

## On the home screen

A phone or tablet can have the host on its home screen, as one icon that opens every app. An iPhone or iPad needs that for [notifications](21-outside-services.md#notifications). There, a sign-in link always opens in Safari and never in the home screen app, which can have cookies of its own. So the host brings the sign-in along, in the way iPB already does:

- **Adding it**: My account, and a card shown on an iPhone or iPad, has “Add to home screen”. It opens a page with the steps, whose web manifest starts the new app with a one-time sign-in for that person. It works once, within 30 minutes. Only a signed-in browser can make one, never an API key.
- **First launch**: if the app has no session yet, it uses the one-time sign-in, with 2FA if the person has it on. The shell takes it out of the address at once. Every later launch arrives with the same spent link, which is ignored.
- **Pasting a link**: the signed-out page has a box, “Have a link? Paste it here.” It takes a sign-in link, an invite or a view link, and goes on as if the link had been opened there. That is how someone signs in again later inside the app.
- **It counts as a new device.** Safari’s keys do not come along, so end-to-end docs do not open there yet. The page with the steps also has a button that copies a [sign-in link](#sign-in-links). Pasting that into the app opens them, and so does a passkey or the recovery key.
- Adding it twice replaces the icon and does not make a second one.
- **An app with its own address** can also have an icon of its own, with its name and picture. Its steps open at that address. The one-time sign-in and the link to paste there are for [that app alone](#at-an-apps-own-address), and the icon is listed as a device of its own.
