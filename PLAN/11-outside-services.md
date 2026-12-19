# Outside services

## Incoming webhooks

Outside services such as Stripe send their own request format and cannot hold a host key. A lambda can be given a hook address for them.

- The owner makes the hook on the host, for one instance. Its address has a long random ID, and can be replaced or turned off at any time.
- The host turns the request into a normal call: the JSON input holds the method, headers, query and the exact raw body (base64), because signatures are checked against the exact bytes.
- **The lambda checks the service’s signature first**, using its own secret, and stops if it is wrong. The address alone proves nothing. The host has no per-service logic.
- The call runs with a hook key. It acts for the owner, but reaches only the collections chosen when the hook was made. It can never open an end-to-end doc.
- By default the host saves the call as a job and answers 200 right away, because most services give up after a few seconds. A hook can be set to wait instead, and then the lambda chooses the status and body. Some services need that for a setup check.
- If the call cannot be queued, the host answers 429 or 503 so the service tries again. Services also send the same event twice at times, so the lambda must use the event’s ID to skip repeats.
- Each hook has its own rate limit and size limit.

## Connected accounts

A person can connect an outside account, such as Google, Microsoft or Spotify, and lambdas can then use it for them. The host does this once, for every app, with OAuth 2.0, the sign-in standard these services share.

- **Adding a service**: the owner adds it on the host with its name, sign-in and token addresses, client ID and client secret. No service is built into the code.
- **Connecting**: a page asks, the host sends the person to the service to approve it, and the host takes the answer at one fixed address of its own. Each service needs only that one return address, whatever the number of apps. The person then lands back on the page they came from.
- **Renewing**: the host keeps the long-lived token, renews it, and saves the new one when the service changes it. It is a host-only secret, sealed with a subkey of the instance root key, and no page or lambda ever gets it.
- **Using it**: a lambda lists the service and the access it needs in its `config.yaml`. During a call it asks the host and gets a short-lived token, only for the person who started the call. A schedule or trigger uses the account of the person who made it, and a webhook uses the owner’s.
- **Disconnecting**: each person sees their connected accounts and what uses them, and can disconnect one at any time. If a service stops accepting a token, the host asks the person to connect again.

## Notifications

An app sends a notification with one verb, `notify`: a title, a text, and optionally a link and an urgency, to a person or a group. How it reaches them is a swappable sender, and every sender is optional.

- **Senders**: iPB, Pushover, and later a native app. iPB accepts Pushover’s request format, so one piece of code serves both, with a different address.
- **Setting up**: the owner adds senders in the host’s `config.yaml`. Each person picks which ones they use, adds their own key, and can mute any app.
- **No sender set up**: `notify` says which senders it reached, which can be none, and the app carries on.
- **End-to-end docs**: a notification passes through the host and the sender, so for an end-to-end doc it can say that something changed, but never what.
- The host’s own alerts use the same senders (see [Alerts](16-operations.md#alerts)).

## Claude connectors

Each app has its own connector for Claude (MCP), at `/_host/mcp/<slug>`, such as `/_host/mcp/todo`. It holds only that app’s tools, so the list stays short.

- **Connecting**: the person makes a connector key on the app’s screen and gives it to Claude with the address. Claude [can send a fixed key](https://claude.com/docs/connectors/custom/remote-mcp) with every request, so no separate sign-in is needed. The key is for that one app and one instance, which the person picks when making it. Someone in two instances makes a key and a connector for each.
- **Lambda tools**: one for each lambda in the app’s list, made from its `describe`.
- **Doc tools**: the doc verbs except watch, for the collections the app’s pages use. An app that saves docs straight from its pages works in Claude with no extra code.
- **Rights**: a tool can do only what the person who connected it can do.
- **End-to-end docs** cannot be read this way, because a connector has no device key.
