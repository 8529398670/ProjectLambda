# Outside services

## Incoming webhooks

Outside services such as Stripe send their own request format and cannot hold a host key. A lambda can be given a hook address for them.

- The owner makes the hook on the host, for one instance. Its settings are in the host’s `config.yaml`. Its address has a long random ID, and can be replaced or turned off at any time.
- The host turns the request into a normal call: the JSON input holds the method, headers, query and the exact raw body (base64), because signatures are checked against the exact bytes.
- **The lambda checks the service’s signature first**, using its own secret, and stops if it is wrong. The address alone proves nothing. The host has no per-service logic.
- The call runs with a hook key. It acts for the owner, but reaches only the collections chosen when the hook was made. It can never open an end-to-end doc, though it can [add new ones](#adding-to-end-to-end-collections). It cannot be set on a lambda that runs [on a person’s computer](20-on-your-computer.md), but the lambda it calls can start one for the owner.
- By default the host saves the call as a job and answers 200 right away, because most services give up after a few seconds. A hook can be set to wait instead, and then the lambda chooses the status and body. Some services need that for a setup check.
- If the call cannot be queued, the host answers 429 or 503 so the service tries again. Services also send the same event twice at times, so the lambda must use the event’s ID to skip repeats.
- Each hook has its own rate limit and size limit.

### Adding to end-to-end collections

A hook can save what arrives in an end-to-end collection without being able to read anything there.

- **Setting it up**: the owner picks the account that gets the docs, and their device signs that this hook’s lambda may add to that collection. The lambda can then use `create` there, and no other doc verb.
- **Sealing**: the host makes a key for the new doc, seals it to that account’s public key, and forgets it. From then on only the account’s devices can open the doc. For docs that a group should get, the hook adds to a [drop box](11-access-and-sharing.md#modes).
- **On the way in**, Cloudflare and the host can read the event, because the outside service sends it that way. The host keeps the input only until the lambda has run, and saves no result or logs of the call.
- A schedule, a trigger or an always-on lambda can be allowed to add in the same way.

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
- **Doc tools**: the doc verbs except watch, for the collections the app’s pages use. An app that saves docs straight from its pages works in Claude with no extra code.
- **Rights**: a tool can do only what the person who connected it can do.
- **End-to-end docs** open only in the collections ticked for the key, which follow the [overall pick](10-encryption.md#the-overall-pick), and only while a call runs. Cloudflare could see or change what passes at that moment (see [Keys that open end-to-end docs](10-encryption.md#keys-that-open-end-to-end-docs)).

### One connector for everything

The owner can connect Claude once, at `/_host/mcp`, for all of [their own accounts](07-people-and-permissions.md#the-owners-own-accounts) and every app in them, and can leave out any account, app or collection.

- **Few tools, whatever the number of apps**: list the accounts, list the apps, show what one app offers, call a lambda, and the doc verbs. Each call names the account and the app it is for.
- **One account at a time**: a call acts in the account it names, with that account’s rights, so nothing crosses over by accident.
- **It is not the owner.** It cannot change the host, add code, read secrets or manage people, unless the owner ticks that as well.
