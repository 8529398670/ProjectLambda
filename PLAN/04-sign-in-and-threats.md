# Sign-in and threat model

## Sign-in and session keys

No page is public except through a view link or a send link, and there are no passwords by default. Sign-in links set a permanent secure, HttpOnly cookie.

- **Sign-in cookie**: it belongs only to the host’s own address. It is never set for a whole domain, so no other site on that domain receives it.
- **App cookie**: the first time a person opens an app, a quick redirect through the host’s address gives that app’s address a cookie of its own from a one-time code, with nothing to click. This works the same for every address, on any domain. It works for that app only.
- **Link cookie**: someone who opens a view link or a send link has no app cookie, so the link gives their browser a small one for that app’s address. It only lets the browser load the one page the link is for and the files the link covers, and ask for the link’s short-lived key. One cookie can hold several open links. It ends when the link does, or when the browser closes.
- The host serves a page file only to a browser with an app cookie or a link cookie for it.
- All of these cookies use the `__Host-` prefix, so browsers refuse to share them with another address or let another address overwrite them. Signing out or revoking the session ends the sign-in cookie and every app cookie.

- A page calls the session endpoint on its own address. The server reads the app cookie and returns a short-lived key for that session.
- The session key is scoped to one instance and to only the lambdas and collections in the `config.yaml` files of that app’s pages, and never past what the user may do (see [Who can open an app](05-people-and-permissions.md#who-can-open-an-app)). A leaked key cannot reach anything else. Switching to another instance gives the page a new key.
- The session endpoint works out which app is asking from its address and the browser’s Origin header, never from the request body, and refuses a request from any other origin. A page cannot ask for another app’s key.
- Injected script could act as the user while on the page, but cannot copy a cookie out. It works like a syscall: the page can only ask.
- All of them are Secure, HttpOnly and SameSite=Lax, and every change needs a CSRF token, as in the webserver spec.
- Sign-in is by sign-in link, with optional 2FA (TOTP) and optional passkeys. No passwords by default.
- Session keys are short-lived (minutes), bound to one app and one session, and die when the session is revoked.
- **View-link keys**: opening a view link trades the link ID for a short-lived key with no user behind it. It can only read and watch the doc or the [set of docs](08-access-and-sharing.md#modes) the link is for, through that one page. It cannot call lambdas, unless the person who made the link allowed specific ones; those run with the same read-only access.
- **Send-link keys**: opening a send link trades the link ID for a short-lived key with no user behind it. It can only add entries to that one drop box, through that one page. It cannot read anything, or call lambdas.
- **Call keys**: the host makes one for each lambda call (see [Calls](10-calls-and-jobs.md#calls)). It ends with the call.
- **Hook, schedule and trigger keys**: the host makes one for each [incoming webhook](11-outside-services.md#incoming-webhooks), [schedule and trigger](10-calls-and-jobs.md#schedules-and-triggers). It never leaves the host.
- **Connector keys**: an API key that a person makes to connect Claude to one app, for one instance (see [Claude connectors](11-outside-services.md#claude-connectors)).
- API keys are `<scope>.<id>.<secret>`; the host stores only a hash of the secret.
- Sign-in has guessing limits per address and per account.

## Threat model

End-to-end encryption protects against a stolen disk, a leaked backup or an operator who looks through stored data. It does not protect against a host that is actively malicious.

- **Served code:** the host serves the client library and the key frame, so a compromised host could send a version that steals keys. Publish a hash of each library release, so a change can be detected.
- **Cloudflare:** it ends HTTPS, so it can read whatever is not end-to-end encrypted, including cookies and session keys, and it could change the code the host serves. It cannot read end-to-end docs, or the keys passed in lambda calls, because both are sealed before they leave the browser.
- **Doc keys in lambda calls:** when a call needs an end-to-end doc, its key and contents pass through the host’s memory on the way to and from the sandbox. They are never stored (see [Doc keys in lambda calls](07-encryption.md#doc-keys-in-lambda-calls)), but a compromised host could copy them during the call. Docs that are never passed to a lambda are not exposed this way.
- **Public keys and access:** the host hands out members’ public keys, so it could swap in its own the first time two people share. Members can compare a short safety code, which covers the signed device list, and devices warn when a known key changes. After that, the host cannot add a device, a member or a right to an end-to-end doc, because members’ devices sign those lists (see [Signed device and access lists](08-access-and-sharing.md#signed-device-and-access-lists)). Someone using a send link has no code to compare, so they have to trust the host for the drop box’s public key.
- **Old versions:** a host could serve an old but genuine copy of a doc. Each device remembers the newest revision it has seen and warns if it gets an older one. A new device starts from the list its approving device gives it; a device set up from the recovery key has no list, so it cannot tell.
- **Lambda signatures:** the host holds the lambdas’ signing keys, so a compromised host could forge a lambda’s change, but not a person’s. Changes by a lambda are always shown as such. On a host-readable doc the host checks the rights by itself, so a compromised host could forge any change there.
- **Repo access:** anyone who can push to a watched repo can run code as that lambda. Treat push rights as admin rights on that lambda.
- **Host escrow:** when it is on, the host can open every doc except those an exempt user is in. Anyone who gets both the host’s data and secret.key can open them too.
