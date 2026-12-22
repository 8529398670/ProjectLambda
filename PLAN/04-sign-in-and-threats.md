# Sign-in and threat model

## Sign-in and session keys

No page is public except through a view link or a send link, and there are no passwords by default. Sign-in links set a permanent secure, HttpOnly cookie.

- **One cookie**: the host and every app share one address (see [One address](03-routes-and-pages.md#one-address)), so one sign-in cookie covers them all. No app needs a cookie or a redirect of its own.
- It is Secure, HttpOnly and SameSite=Lax, and uses the `__Host-` prefix, so browsers never share it with another site on the same domain or let one overwrite it. Every change needs a CSRF token, as in the webserver spec. Signing out or revoking the session ends it.
- **Session keys**: when a page opens, the shell asks the session endpoint for a short-lived key for it and keeps that key to itself. The page never gets it (see [The shell](03-routes-and-pages.md#the-shell)).
- The key is scoped to one instance and to only the lambdas and collections in that page’s own `config.yaml`, and never past what the user may do. A lambda it calls can also use the [collections it lists itself](10-calls-and-jobs.md#calls), with the same user’s rights (see [Who can open an app](05-people-and-permissions.md#who-can-open-an-app)). Switching to another instance gives the page a new key.
- Every endpoint that uses the cookie accepts a change only when the browser’s Origin header is the host’s own address. A page in its locked frame sends `null`, so it cannot use the cookie or ask for a key.
- Injected script could act as the user inside that one page, but there is no cookie or key for it to copy out. It works like a syscall: the page can only ask.
- Sign-in is by sign-in link, with optional 2FA (TOTP) and optional passkeys. No passwords by default.
- Session keys are short-lived (minutes), bound to one page and one session, and die when the session is revoked.
- **View-link keys**: opening a view link trades the link ID for a short-lived key with no user behind it. It can only read and watch the doc or the [set of docs](08-access-and-sharing.md#modes) the link is for, through that one page. It cannot call lambdas, unless the person who made the link allowed specific ones; those run with the same read-only access. The shell gets the key again from the link whenever the page is reloaded, so it needs no cookie, and it uses only that key even if the person is signed in.
- **Send-link keys**: opening a send link trades the link ID for a short-lived key with no user behind it. It can only add entries to that one drop box, through that one page. It cannot read anything, or call lambdas.
- **Call keys**: the host makes one for each lambda call (see [Calls](10-calls-and-jobs.md#calls)). It ends with the call.
- **Hook, schedule and trigger keys**: the host makes one for each [incoming webhook](11-outside-services.md#incoming-webhooks), [schedule and trigger](10-calls-and-jobs.md#schedules-and-triggers). It never leaves the host.
- **Connector keys**: an API key that a person makes to connect Claude to one app, for one instance (see [Claude connectors](11-outside-services.md#claude-connectors)).
- **Helper keys**: each linked computer has one. It can only collect the jobs, packages and helper updates for the person who linked it, and send back results. Each job brings its own call key (see [Lambdas on your own computer](21-on-your-computer.md)).
- API keys are `<scope>.<id>.<secret>`; the host stores only a hash of the secret.
- Sign-in has guessing limits per address and per account.
- People join by an [invite](24-everyday-management.md#inviting-people). An owner who has lost every device gets back in with [a command on the machine](24-everyday-management.md#getting-the-owner-back-in).

## Threat model

End-to-end encryption protects against a stolen disk, a leaked backup or an operator who looks through stored data. It does not protect against a host that is actively malicious.

- **Served code:** the host serves the client library and the shell, so a compromised host could send a version that steals keys. Publish a hash of each library release, so a change can be detected.
- **One address for every app:** the browser no longer separates the apps by itself. The locked frame does, so it must never be loosened for one app’s sake, and a host test checks it in real browsers on every change to the shell. Script injected into the shell or the host’s screens would reach every app, so they run only the host’s own script files and show names and titles as plain text.
- **Cloudflare:** it ends HTTPS, so it can read whatever is not end-to-end encrypted, including cookies and session keys, and it could change the code the host serves. It cannot read end-to-end docs, or the keys passed in lambda calls, because both are sealed before they leave the browser.
- **Doc keys in lambda calls:** when a call needs an end-to-end doc, its key and contents pass through the host’s memory on the way to and from the sandbox. They are never stored (see [Doc keys in lambda calls](07-encryption.md#doc-keys-in-lambda-calls)), but a compromised host could copy them during the call. Docs that are never passed to a lambda are not exposed this way.
- **Public keys and access:** the host hands out members’ public keys, so it could swap in its own the first time two people share. Members can compare a short safety code, which covers the signed device list, and devices warn when a known key changes. After that, the host cannot add a device, a member or a right to an end-to-end doc, because members’ devices sign those lists (see [Signed device and access lists](08-access-and-sharing.md#signed-device-and-access-lists)). Someone using a send link has no code to compare, so they have to trust the host for the drop box’s public key.
- **Old versions:** a host could serve an old but genuine copy of a doc. Each device remembers the newest revision it has seen and warns if it gets an older one. A new device starts from the list its approving device gives it; a device set up from the recovery key has no list, so it cannot tell.
- **Lambda signatures:** the host holds the lambdas’ signing keys, so a compromised host could forge a lambda’s change, but not a person’s. Changes by a lambda are always shown as such. On a host-readable doc the host checks the rights by itself, so a compromised host could forge any change there.
- **Repo access:** anyone who can push to a watched repo can run code as that lambda. Treat push rights as admin rights on that lambda.
- **Sign-in links made by an admin:** whoever makes a new sign-in link for someone could open it and act as that person, host-readable docs included. That is why it is limited to people below the admin’s role who are in no other instance, and the person is always told (see [Helping someone who is stuck](24-everyday-management.md#helping-someone-who-is-stuck)). End-to-end docs stay shut.
- **Host escrow:** when it is on, the host can open every doc except those an exempt user is in. Anyone who gets both the host’s data and secret.key can open them too.
- **Data saved on a device:** for working offline, the shell keeps docs on the device, sealed with a key in the same browser. That stops other sites and copied files, not someone who holds the unlocked device. Revoking a device deletes them only at its next contact. An admin can turn this off (see [Privacy and limits](20-offline.md#privacy-and-limits)).
- **Linked computers:** a compromised host could send bad code to every computer with the helper. The sandbox, and approvals that are given only on the computer, limit what it reaches, and helper updates need a signature from a key that the host does not have. The first install trusts the host (see [What the person does not have to trust](21-on-your-computer.md#what-the-person-does-not-have-to-trust)).
- **The owner of a linked computer:** they can read or change whatever runs there. Lambda code is encrypted on the disk, but not from them, so no secret is ever sent there, only their own service keys (see [What the host does not trust it with](21-on-your-computer.md#what-the-host-does-not-trust-it-with)).
