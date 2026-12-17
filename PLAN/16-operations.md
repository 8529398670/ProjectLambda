# Operations

## Local development

One command runs the host on a laptop with a folder of lambdas and pages, using the local process runner and test data. Firecracker needs Linux with KVM, so Macs use the local process or container runner for daily work. Firecracker tests run over SSH on a Linux machine with KVM, whose address is set in the config, in a test instance with its own data and with CPU, memory and disk caps, so they cannot disturb the live apps.

- Saving a file reloads the lambda or page.
- One command calls a lambda with sample JSON and prints the envelope and logs.
- The same tests run against the local runner and Firecracker, to catch differences before release.

## Alerts

The host tells the owner when something needs attention. Where alerts go and the limits that set them off are in the host’s `config.yaml`. They use the same senders as [notifications](11-outside-services.md#notifications).

- Alerts cover low disk space, a failed backup or restore test, a failed build, a lambda that keeps failing, and a connected service that stopped working.
- A small check on a different machine watches the host itself, because a host that is down cannot report it. It uses the public address, so it also notices when the tunnel is down.

## Removing apps, pages and lambdas

- Removing an app removes only its `config.yaml`. Its pages, lambdas and data stay, because another app may use them.
- Each piece can be removed on its own. Removing a lambda stops its schedules, triggers and webhooks at once. Deleted docs and files go to the trash (see [How long things are kept](06-data.md#how-long-things-are-kept)).
- If a lambda or page disappears from its repo, it stops being served, but its data is kept.
- Removing a person is covered in [Removing a user](05-people-and-permissions.md#removing-a-user).
