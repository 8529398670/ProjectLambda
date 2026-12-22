# Sign-in

## Sign-in and session keys

No page is public except through a view link or a send link, and there are no passwords by default. Sign-in links set a permanent secure, HttpOnly cookie.

- **One cookie**: the host and every app share one address (see [One address](12-routes-and-addresses.md#one-address)), so one sign-in cookie covers them all. No app needs a cookie or a redirect of its own.
- It is Secure, HttpOnly and SameSite=Lax, and uses the `__Host-` prefix, so browsers never share it with another site on the same domain or let one overwrite it. Every change needs a CSRF token, as in the webserver spec. Signing out or revoking the session ends it.
- **Session keys**: when a page opens, the shell asks the session endpoint for a short-lived key for it and keeps that key to itself. The page never gets it (see [The shell](13-ui-pages.md#the-shell)).
- The key is scoped to one instance and to only the lambdas and collections in that page’s own `config.yaml`, and never past what the user may do. A lambda it calls can also use the [collections it lists itself](40-calls-and-jobs.md#calls), with the same user’s rights (see [Who can open an app](21-people-and-permissions.md#who-can-open-an-app)). Switching to another instance gives the page a new key.
- Every endpoint that uses the cookie accepts a change only when the browser’s Origin header is the host’s own address. A page in its locked frame sends `null`, so it cannot use the cookie or ask for a key.
- Injected script could act as the user inside that one page, but there is no cookie or key for it to copy out. It works like a syscall: the page can only ask.
- Sign-in is by sign-in link, with optional 2FA (TOTP) and optional passkeys. No passwords by default.
- Session keys are short-lived (minutes), bound to one page and one session, and die when the session is revoked.
- **View-link keys**: opening a view link trades the link ID for a short-lived key with no user behind it. It can only read and watch the doc or the [set of docs](32-access-and-sharing.md#modes) the link is for, through that one page. It cannot call lambdas, unless the person who made the link allowed specific ones; those run with the same read-only access. The shell gets the key again from the link whenever the page is reloaded, so it needs no cookie, and it uses only that key even if the person is signed in.
- **Send-link keys**: opening a send link trades the link ID for a short-lived key with no user behind it. It can only add entries to that one drop box, through that one page. It cannot read anything, or call lambdas.
- **Call keys**: the host makes one for each lambda call (see [Calls](40-calls-and-jobs.md#calls)). It ends with the call.
- **Hook, schedule and trigger keys**: the host makes one for each [incoming webhook](44-outside-services.md#incoming-webhooks), [schedule and trigger](40-calls-and-jobs.md#schedules-and-triggers). It never leaves the host.
- **Connector keys**: an API key that a person makes to connect Claude to one app, for one instance (see [Claude connectors](44-outside-services.md#claude-connectors)).
- **Helper keys**: each linked computer has one. It can only collect the jobs, packages and helper updates for the person who linked it, and send back results. Each job brings its own call key (see [Lambdas on your own computer](43-on-your-computer.md)).
- API keys are `<scope>.<id>.<secret>`; the host stores only a hash of the secret.
- Sign-in has guessing limits per address and per account.
- People join by an [invite](22-everyday-management.md#inviting-people). An owner who has lost every device gets back in with [a command on the machine](22-everyday-management.md#getting-the-owner-back-in).
