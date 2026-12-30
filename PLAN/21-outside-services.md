# Outside services

## Incoming webhooks

Outside services such as Stripe send their own request format and cannot hold a host key. A lambda can be given a hook address for them.

- The owner makes the hook on the host, for one instance. Its settings are in that instance’s `config.yaml`. Its address has a long random ID, and can be replaced or turned off at any time.
- The host turns the request into a normal call: the JSON input holds the method, headers, query and the exact raw body (base64), because signatures are checked against the exact bytes.
- **The lambda checks the service’s signature first**, using its own secret, and stops if it is wrong. The address alone proves nothing. The host has no per-service logic.
- The call runs with a hook key. It acts for the owner, but reaches only the collections chosen when the hook was made. It can never open an end-to-end doc, though it can [add new ones](#adding-to-end-to-end-collections). It cannot be set on a lambda that runs [on a person’s computer](20-on-your-computer.md), but the lambda it calls can start one for the owner.
- By default the host saves the call as a job and answers 200 right away, because most services give up after a few seconds. A hook can be set to wait instead, and then the lambda chooses the status and body. Some services need that for a setup check.
- If the call cannot be queued, the host answers 429 or 503 so the service tries again. Services also send the same event twice at times, so the lambda must use the event’s ID to skip repeats.
- Each hook has its own rate limit and size limit. At most 200 of its jobs wait or run, and after that it answers 503.
- **Removing a hook**, turning it off or allowing it less also cancels what came in and has not ended.

### Adding to end-to-end collections

A hook can save what arrives in an end-to-end collection without being able to read anything there.

- **Setting it up**: the owner picks the account that gets the docs, and their device signs that this hook’s lambda may add to that collection. The lambda can then use `create` there, and no other doc verb.
- **Sealing**: the host makes a key for the new doc, seals it to that account’s public key, and forgets it. From then on only the account’s devices can open the doc. For docs that a group should get, the hook adds to a [drop box](11-access-and-sharing.md#modes).
- **On the way in**, Cloudflare and the host can read the event, because the outside service sends it that way. The host keeps the input only until the lambda has run, and saves no result or logs of the call.
- A schedule, a trigger or an always-on lambda can be allowed to add in the same way.

## Public sites

An app can have a website that anyone can open with no account, such as a blog. It is made of **frozen files**: a lambda builds the pages ahead of time, and a separate small web server hands them out. A visit never runs a lambda and never reaches the host.

- **Setting one up**: the owner adds a route for the site’s address to the tunnel by hand, to the port of the site server, and adds the site to the app’s `config.yaml` with its instance and the lambdas that may publish to it. This is done on a screen, signed in, and never with an API key, by a connector or from a repo.
- **An address of its own**: a site is never at the main address or at [an app’s own address](03-routes-and-addresses.md#an-apps-own-address), and no two sites share one. Two that want to change places go by way of a third address, because the owner allows one change at a time. There is no shell there, no sign-in and no cookie.
- **Who can publish**: only the lambdas listed for the site. As in a [collection that only lambdas write](09-data.md#collections-that-only-lambdas-write), the lambda keeps the rules about which person may publish what. A call from a viewer, a view link or a [public endpoint](#public-endpoints) can never publish.
- **What it can hold**: HTML, CSS, scripts, pictures, fonts, video, feeds, a sitemap and plain downloads. A lambda can name a file that is in the host by its ID, so a picture does not pass through the lambda. The site gets a copy, and the file in the host stays as private as it was.
- **The type** of a file comes from its name, from a fixed list. Anything not on the list is sent as a download.
- **Redirects and missing pages**: an update can also hold redirects, and a page to show for an address that does not exist.
- **Unlisted pages** have an address that nobody can guess. The lambda leaves them out of lists, feeds and the sitemap, and marks them so that search engines are told not to list them.

### Updating a site

A lambda starts an update, adds and removes files, and finishes it. Until then visitors see the site as it was, and then all of the update shows at once. An update that is cancelled or fails changes nothing.

- **Only what changed**: an update names the files that are new, different or gone, and everything else stays. Files are saved by a hash of their contents, so one that comes out the same costs nothing. Editing a post updates that post and the few pages that list it, however many others there are.
- **Shared parts**: whatever is the same on many pages, such as the header, menu, footer or list of recent posts, is saved once as a **part**. A page has only a mark where the part goes, and the site server puts it in as it sends the page. A new menu is then one changed file, and every page shows it at once.
- **Parts are plain**: the server only puts text in place of a mark. A part holds no logic and no other parts, and an update that uses a part the site does not have is refused.
- **Styles and scripts** are files of their own, so new colors, fonts or spacing also change one file.
- **When every page really has to change**, such as a new layout of the HTML itself, a [job](17-calls-and-jobs.md#long-jobs) builds them all as one update. Visitors keep the old site until it is done.
- **One update at a time** for each site. A second one waits its turn, and the lambda reads its docs after its turn has come, so an older list of posts never lands on top of a newer one. An update that is left alone for 15 minutes is cancelled.
- **Going back**: the host keeps the last 5 versions of each site for up to 30 days, and the owner or an instance admin can go back to one. A version from before a page was taken down would bring that page back, so the screen lists what would return. Someone who can take a page down can also delete it from the kept versions.

### Timed posts and private drafts

- **From host-readable docs**: a [schedule](17-calls-and-jobs.md#schedules-and-triggers) runs the lambda at the time a post should appear or go away.
- **From end-to-end docs**: a page passes the draft to the lambda in a [keyed call](10-encryption.md#doc-keys-in-lambda-calls), so drafts can stay end-to-end. What is published is public from then on.
- **Ready ahead of time**: no schedule can open an end-to-end doc, so an update can also be finished now and given a time. The host can read it, keeps it sealed on disk, away from the site server, and puts it live at that time. The screen says that the host can read it.
- **No old page over a newer one**: while an update waits, another one that touches the same files is refused with 409, which names the waiting one. The lambda then replaces or cancels that one as part of the new update.

### The site server

One small program of the host’s own serves every site. It runs in a container of its own, so it holds no app code and one is enough.

- **What it can reach**: one folder, which it can only read, with the live files of the sites. It has no database, keys, `config.yaml` or sockets, no way to the host or the runner, and no connections out. Whoever broke into it would find only what is public already. Kept versions and waiting updates are not in that folder.
- **It stays up**: the sites are still served while the host is being updated or is down.
- **Its limits**: 128 MB of memory, half a CPU, and 5 MB a second for all sites together. Past 300 requests a minute, one visitor address gets 429. A crawler can therefore make the sites slow, but not the apps.
- **Only the tunnel can connect**, as for [the host](03-routes-and-addresses.md#reaching-the-host). It answers an address that is not a site with a plain 404.
- **Headers**: a page can load scripts, styles and frames only from its own site and the site’s `allowed_hosts`, and inline scripts never run. A script that slips into a post or comment is therefore not run. No other site can show the pages inside its own, except those in `framed_by`, which the panel of an [add-in](05-contract.md#clients-outside-the-host) needs.
- **No copies at Cloudflare**: answers carry a tag of their contents, part texts included, and are checked before a browser uses its copy. Something taken down is gone at once, except from what others have saved.
- **A real flood** has to be stopped at Cloudflare, before it takes up the connection. The owner sets that up there.
- **Logs** hold counts and errors, never who visited.

## Public endpoints

Some things cannot be frozen, such as a comment, a form, a search through a lot of text, or a server that talks to other servers. For these, an app can have a few live addresses that run a lambda for anyone. None exist until the owner adds one, and most apps need none.

- **Setting one up**: like a site, by the owner on a screen, in the app’s `config.yaml`. Each names its lambda, instance, path, methods, collections and secrets.
- **Where it is**: at the address of a public site, under `/_live/`. The owner adds a second route to the tunnel for that path, to the host’s own port, so the site server still has no way to the host. An endpoint that has to be at another path, such as `/.well-known/webfinger`, gets a route for that one. At a site’s address the host answers only the paths of its endpoints, and everything else is a plain 404.
- **What the lambda gets** is as for an [incoming webhook](#incoming-webhooks): the method, headers, query and exact raw body. Cookies and the visitor’s address are left out. In place of the address it gets a code that is the same for one visitor for a day.
- **What it gives**: the status, a type from a fixed list, a few allowed headers, and the body. Cookies are dropped, and the page rules are those of the site. The answer has to come within 10 seconds.
- **Text from a visitor** is never trusted. The lambda checks it, and it is escaped before it goes on a page.

### What an endpoint can reach

The call acts for **nobody**. It has no person, no role and no rights of the owner, and reaches only what the owner ticked for that endpoint:

| What | Rule |
| --- | --- |
| Reading and changing docs | Only in [collections that only lambdas write](09-data.md#collections-that-only-lambdas-write) that list its lambda, each ticked as `read` or `write` |
| End-to-end collections | It can be allowed to [add new docs](#adding-to-end-to-end-collections), as a webhook can, and never to read one. On [Most private](10-encryption.md#the-overall-pick) this is all it can do |
| Secrets and [datasets](09-data.md#datasets) | Only the ones ticked, even if its lambda lists others |
| Other lambdas | The ones its lambda lists, within the same limits |
| Never | Connected accounts, people and groups, notifications, schedules, jobs, publishing to a site, and lambdas on a person’s computer |

- **Work that needs more** is done afterwards. The endpoint saves a doc, and a [trigger or schedule](17-calls-and-jobs.md#schedules-and-triggers) of a real person takes it from there. A comment, for example, is saved, looked at, and then published with the page.
- **The sandbox** is always a fresh one, thrown away after the call.

### Keeping the apps fast

Every call costs a sandbox, so a crawler or a flood must never take what the apps need.

- **A small part of the machine**: all public calls together get one sandbox at a time, with 1 CPU and 512 MB, out of what [all sandboxes](24-config-reference.md#host) use. Lambdas called by it count too, and never use the reserve for nested calls.
- **Apps go first**: a public call starts only when no call of a signed-in person is waiting, and never takes a sandbox that is kept ready for one.
- **A short queue**: 20 calls can wait, for 10 seconds at most. Past that the answer is 503 with `Retry-After`.
- **Limits**: one visitor address gets 30 calls a minute, and one endpoint 5,000 a day. A request can have 64 KB. The host also keeps few connections open for all endpoints together, so slow visitors cannot use them up.
- **Saved answers**: an endpoint that only reads can set how long its answer is kept, and the same question is then answered without a sandbox. Several that ask it at once wait for one run. Only the query fields the endpoint names count, and any other is ignored, so made-up ones cannot get around it.
- **Crawlers are told to stay out** of `/_live/`, in the `robots.txt` of each site and in every answer. The limits are for those that do not listen.
- **One switch** on the Public screen turns off every endpoint, or everything public, at once.

These numbers are starting points, and are settings in the host’s `config.yaml`. The step that builds this tries them with a crawler running flat out while the time of a normal app call is measured.

## Connected accounts

A person can connect an outside account, such as Google, Microsoft or Spotify, and lambdas can then use it for them. The host does this once, for every app, with OAuth 2.0, the sign-in standard these services share. Services that only have an API key work too (see [Services that use a key](#services-that-use-a-key)).

- **Adding a service**: the owner adds it in the host’s `config.yaml` with its name, sign-in and token addresses, client ID and client secret. No service is built into the code.
- **Connecting**: a page asks, the host sends the person to the service to approve it, and the host takes the answer at one fixed address of its own. Each service needs only that one return address, whatever the number of apps. The person then lands back on the page they came from.
- **Renewing**: the host keeps the long-lived token, renews it, and saves the new one when the service changes it. It is sealed with a subkey of the instance root key, and no page or lambda ever gets it.
- **Using it**: a lambda lists the service and the access it needs in its `config.yaml`. During a call it asks the host and gets a short-lived token, only for the person who started the call. A schedule or trigger uses the account of the person who made it, and a webhook uses the owner’s.
- **Disconnecting**: each person sees their connected accounts and what uses them, and can disconnect one at any time. If a service stops accepting a token, the host asks the person to connect again.

### Services that use a key

Many services give out a plain API key and have no OAuth sign-in. They are added and used in the same place:

- **Adding one**: the owner adds it in the host’s `config.yaml` with its name, a link that says where to get a key, and the fields to fill in, such as one key, or an ID and a secret.
- **Three levels**: a person can enter their own key, an instance admin one for the instance, and the owner one for the whole host. The nearest one is used, so a person’s own comes first. If a key fails, the person is told, and the host does not move on to the next level by itself, so nobody uses up someone else’s allowance by surprise.
- **Entering it**: the host’s key goes in the host’s `config.yaml`, and an instance’s in that instance’s (see [Keys and tokens](24-config-reference.md#keys-and-tokens)). A person enters their own on the host’s screen. A page opens that screen with the `connect` verb, and learns only whether there is a key and at which level.
- **Using it**: a lambda lists the service under `accounts`, as with any other, and asks for the key during a call. It gets the key itself, because the service expects it. A schedule, trigger or always-on lambda uses the key of the person it acts for.
- **A daily limit**: each key can have one. The host counts how often it hands the key out, and past the limit the lambda gets 429 until the next day (UTC).
- **On a person’s own computer**, a lambda can get only that person’s own key, never the instance’s or the host’s.
- A person’s own key is sealed like the tokens above.

A [secret](07-people-and-permissions.md#limits-and-secrets) is different: it belongs to one instance and the lambdas listed with it, and only whoever manages that instance sees that it exists.

## Notifications

An app sends a notification with one verb, `notify`, to a person or a group. Each one goes into the person’s list on the host, and out through the senders they chose. Every sender is swappable and optional.

| Sender | Setting it up | Good to know |
| --- | --- | --- |
| Device: a phone, tablet or computer, through the browser (Web Push) | Nothing for the owner; the host makes its own keys. Each person turns it on once per browser, with a tap | The shell asks, so one yes at the main address covers every app. On an iPhone or iPad, the host has to be [on the home screen](https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados/) first (see [how](06-sign-in.md#on-the-home-screen)). It is [sealed to the device](https://www.rfc-editor.org/rfc/rfc8291), so Apple, Google, Mozilla and Microsoft carry it but cannot read it. The sending code comes from iPB, which already works this way |
| Pushover | The owner puts its app token in the host’s `config.yaml`. Each person adds their own key | [Up to](https://pushover.net/api) 1,024 characters of text and 250 of title. Pushover can read it |
| iPB | The same, plus the address of the iPB server | It takes Pushover’s field names and has the same limits, so the same code serves both. It keeps its own inbox for 30 days |
| A native app | Later | |

- **What it holds**: a title and a text, and optionally a link, an urgency (`low`, `normal` or `high`), the doc it is about, a time after which it is pointless, and a tag. A newer one with the same tag takes the place of the older one in the list, and on devices where the sender can do that.
- **Only for people who may see it**: if it names a doc, anyone who cannot read that doc is left out.
- **Too long for a sender**: the host cuts the text before sending, because iPB and Pushover take at most 1,024 characters and iPB refuses anything longer. Their links can have 512 characters. A device gets at most 3,993 bytes in all. The link opens the rest.
- **Urgency**: for Pushover and iPB, `low` is priority -1, `normal` is 0 and `high` is 1. For a device it is the Web Push urgency of the same name.
- **On a device**: every notification shows the host’s icon and the system sound, because a web app cannot change either on an iPhone. The app’s name therefore starts the title, such as “Todo: Card due”. A tap opens the link inside the host, and the icon’s badge shows how many are unread.
- **An app with its own address** needs no yes of its own. If its [icon](06-sign-in.md#on-the-home-screen) is on a home screen, it can ask for one there and then gets that app’s notifications only. The person’s list of devices shows both, and there they choose which one shows that app’s.
- **Always something to see**: an iPhone takes the permission away from a web app that gets a push and shows nothing, so the host never sends a silent one to update a screen.
- **The list**: the bar shows how many are unread, and the list keeps them for 30 days. It works with no sender at all, and something read on one device is read on all of them.
- **Each person chooses**, for each app: which senders, the lowest urgency for each, or none at all. They can also set quiet hours in their own time zone, when only `high` gets through and the rest waits in the list. Until they choose, every sender they have set up is used.
- **Already looking**: while the person has that app open in front of them, it shows there and the senders are skipped. They can turn this off.
- **Sending**: notifications wait in a saved queue, so a restart loses none, and a failed one is tried again until it is out of date, a day by default. `notify` answers at once with the senders it will use, which can be none, and the app carries on.
- **Devices that are gone**: when the push service says a browser no longer exists, the host removes it. Signing out on a device stops its notifications too. The host sends only to the push services of Apple, Google, Mozilla and Microsoft, whatever address a browser gives.
- **Limits**: each app can send one person 60 an hour by default. Past that they go only in the list.
- **End-to-end docs**: the host writes the notification, so for an end-to-end doc it can say that something changed, but never what.
- The host’s own alerts use the same senders (see [Alerts](23-operations.md#alerts)).

## Claude connectors

Each app has its own connector for Claude (MCP), at `/_host/mcp/<slug>`, such as `/_host/mcp/todo`. It holds only that app’s tools, so the list stays short. The owner can also have [one for everything](#one-connector-for-everything).

- **Connecting**: the person makes a connector key on the app’s screen and gives it to Claude with the address. Claude [can send a fixed key](https://claude.com/docs/connectors/custom/remote-mcp) with every request, so no separate sign-in is needed. The key is for that one app and one instance, which the person picks when making it. Someone in two instances makes a key and a connector for each.
- **Lambda tools**: one for each lambda in the app’s list, made from its `describe`.
- **Doc tools**: the doc verbs except watch, for the collections the app’s pages use. An app that saves docs straight from its pages works in Claude with no extra code. A page can have a [`guide`](24-config-reference.md#page), a short text that tells Claude what its collections hold.
- **Rights**: a tool can do only what the person who connected it can do.
- **End-to-end docs** open only in the collections ticked for the key, which follow the [overall pick](10-encryption.md#the-overall-pick), and only while a call runs. Cloudflare could see or change what passes at that moment (see [Keys that open end-to-end docs](10-encryption.md#keys-that-open-end-to-end-docs)).

### One connector for everything

The owner can connect Claude once, at `/_host/mcp`, for all of [their own accounts](07-people-and-permissions.md#the-owners-own-accounts) and every app in them, and can leave out any account, app or collection.

- **Few tools, whatever the number of apps**: list the accounts, list the apps, show what one app offers, call a lambda, and the doc verbs. Each call names the account and the app it is for.
- **One account at a time**: a call acts in the account it names, with that account’s rights, so nothing crosses over by accident.
- **It is not the owner.** It cannot change the host, add code, read secrets or manage people, unless the owner ticks that as well.
