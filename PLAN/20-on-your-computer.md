# Lambdas on your own computer

A lambda can run on a person’s own computer instead of the host. The person installs one small program, the **helper**, which starts by itself after a reboot and serves every app. It is optional, and no app should need it just to work.

## When to use it

| Only their computer can | Example |
| --- | --- |
| See their files | File each new scan that lands in a folder |
| Reach their local network and devices | Print a label, or read from a scanner or a NAS |
| Open end-to-end docs with no page open | A nightly job on private docs, without the host handling a key |
| Lend its own processor | Convert 900 photos without using the host’s memory |

- If the page is open and the work only needs processing power, the page can run WebAssembly itself (see `wasm` in the [config reference](24-config-reference.md#page)).
- If the work only needs the internet, a normal lambda is better, because the host is always on.
- The print helper in MastersClosetTracker is this same idea, built by hand for one app. With the helper, no app needs its own installer, updater or token.

## The helper

- **It is still a lambda.** `runs_on: computer` in its `config.yaml` is the only switch. Calls, jobs, schedules, triggers, logs and undo work as they do for any other.
- **One helper, every app.** The host and its apps share [one address](03-routes-and-addresses.md#one-address) and one sign-in, so linking a computer once is enough.
- **Whose work it does**: only calls, schedules and triggers of the person who linked it, in any instance they are in. It never runs anyone else’s.
- **Connecting**: the helper opens the connection to the host. Jobs arrive as server-sent events, and results go back by POST. No port is opened to the network, and it works through the tunnel.
- **More than one computer**: each has a name. The person picks which one is used by default, and a call, schedule or trigger can name another.

### Installing it

My account shows a one-line command to paste into Terminal or PowerShell. It carries a token that works once, within 15 minutes, and it checks the program’s SHA-512 before running it. No administrator is needed. The way to install, start and update comes from the MastersClosetTracker client, which already does this on all three systems.

| System | Starts | Kept running by |
| --- | --- | --- |
| macOS (Apple silicon) | When the person signs in to the computer | A launchd agent |
| Windows (Intel and AMD) | When the person signs in to the computer | The Run key, and a scheduled task that starts it if it is not running |
| Linux (Intel, AMD and ARM) | With the computer. Without systemd, when the person signs in | A systemd service of the account |

- It belongs to one account on the computer, not to the whole computer, so it sees only what that account can.
- **Removing it**: `uninstall` takes away everything it added. Revoking the computer in My account ends its key and stops its jobs at once.

### When the computer is off

- A `start`, a schedule or a trigger waits until the computer is back, for 7 days by default (`wait_for_computer`), and then fails with the code `computer_offline`.
- A `call` waits for its answer, so it fails with that code at once.
- Several missed runs of one schedule become one.
- If the computer goes to sleep during a job, the job starts again from its last saved place when it is back (see [Long jobs](17-calls-and-jobs.md#long-jobs)).
- If only the connection drops, the running job carries on. Its result waits on the computer, encrypted, until the host can be reached. Nothing new starts, because each run needs a key from the host.

## What it can run

Only WebAssembly. The lambda’s folder has a `main.wasm` or a `main.js` in place of `main`.

- **The runtime** is the host’s own [WebAssembly runner](18-sandbox.md#the-webassembly-runner): wazero, with QuickJS for JavaScript, so one sandbox covers both. wazero is written in Go with no C code, so the helper stays one file.
- **Input and output** are the same as for any lambda: JSON in, JSON out, and the same host verbs, through the [same functions](18-sandbox.md#how-it-calls-the-host).
- **Always fresh**: every run gets a new sandbox.
- **What it cannot do**: run other programs or a shell, use the graphics card, or use npm packages that need Node. JavaScript is slower here than in a browser, so heavy work belongs in a compiled `main.wasm`.
- **Limits**: a run gets the memory its `config.yaml` asks for, up to the cap for computers in the host’s `config.yaml`, and the person can set a lower cap on the computer. These runs do not count toward the person’s limits for sandboxes on the host.

## Encrypted until it runs

A lambda’s code is never readable on the computer’s disk, and is never unpacked there.

1. **Pack**: for each version, the host puts the lambda’s files, and the shared folders it lists, in one package and records its SHA-512. It encrypts the package with a random key made for that version (XChaCha20-Poly1305).
2. **Send**: the helper downloads the encrypted package and stores it that way. Cloudflare sees only ciphertext.
3. **Run**: each job brings the package key and the SHA-512, sealed to that helper’s own public key with the same hybrid sealed box as everything else. The helper holds the package key only in memory, and wipes it after the run.
4. **Check**: the helper decrypts the package in memory and compares the SHA-512. On a mismatch it runs nothing and downloads the package once more. If that one is wrong too, the job fails with the code `bad_package`.
5. **Load**: the runtime loads the code from memory. Its cache of compiled code on disk stays off, because that would leave a readable copy. The lambda reads the other files in its package from memory, with a verb.

- **A revoked or stolen computer** gets no more package keys, so the packages saved on it cannot be opened.
- **The helper’s own data** is encrypted too: its settings, the approvals, and results that are waiting. The key is in the system’s key store. A Linux computer without a key store keeps it in a file that only that account can read, which is weaker.
- **The helper program itself** is not encrypted, because the system has to be able to start it. There are no secrets in it. Its SHA-512 is checked when it is installed, and its SHA-512 and signature at every update.
- **What this does not stop**: whoever controls the computer can read the memory of a running program, and the system may move memory to disk. Encryption protects the code in copied files, backups and on a stolen disk, not from the computer’s owner. The [rules below](#what-the-host-does-not-trust-it-with) cover that.

## What it can touch

Nothing, until the person says yes on that computer. A lambda asks by name in its `config.yaml`, and the person picks the real thing:

```yaml
runs_on: computer
computer:
  folders: {scans: read}     # read, or write (which includes reading and deleting)
  addresses: [scanner]
  print: true
```

| Asks for | The person picks | The lambda can then |
| --- | --- | --- |
| A folder | Which folder it is | List and read files there, and with `write` also change and delete them, by names inside it. It never learns the folder’s path |
| An address | Which device or server on the local network it is | Send HTTP and HTTPS requests to it |
| Printing | Which printer | Send it a PDF or an image |

- **Approved on the computer, not on the host.** The helper has its own small page, which only that computer can open and which needs a one-time code from the helper, so another website cannot use it. The same can be done by command. The host can ask, but it cannot approve.
- **For one lambda at a time.** A new version keeps the approvals. If it asks for more, the new part waits for a yes.
- **Taking it back**: the person can stop any approval, or pause the whole helper, at any time.
- **Not approved yet**: the verb fails with the code `not_approved`, and the person gets a [notification](21-outside-services.md#notifications) that says what the lambda is asking for.
- **Folders are never mounted into the sandbox**, because a mounted folder can be escaped with a path such as `../`. Every file goes through a verb of the helper, which opens it with Go’s `os.Root`, so neither a path nor a link can lead outside the folder.
- **The internet**: a lambda reaches only the hosts in its `allowed_hosts`, as on the host. The helper looks up the names itself and refuses private addresses that were not approved.
- **New files can start a run**: a [trigger](17-calls-and-jobs.md#schedules-and-triggers) can watch an approved folder.

## End-to-end docs

This is off when a computer is linked. The person can then approve the computer as one of their devices, in the same way as a new browser (see [Signed device and access lists](11-access-and-sharing.md#signed-device-and-access-lists)).

- The helper then has its own device keys, kept in the system’s key store. It opens and seals the docs itself, so the host never handles their keys.
- Schedules and triggers on that computer can use end-to-end docs, in the collections chosen for them. Nowhere else can they do so without [host escrow](10-encryption.md#host-escrow).
- **The owner’s own accounts**: the owner picks which of them the computer may open. It gets the user keys of those only, never the owner key.
- A change it makes is signed by that computer’s device key, and names the lambda.
- After a run has opened an end-to-end doc, its result is sealed to the person’s user key, its logs are not saved, and any lambda it calls on the host gets a [keyed call](10-encryption.md#doc-keys-in-lambda-calls).
- Without this approval, a call to a lambda on the computer cannot use end-to-end docs. A page never passes doc keys to it.

## What the host does not trust it with

The computer’s owner can change anything on it, the helper included. So the host treats whatever comes from it as if the person had sent it by hand.

- **No secrets**: a lambda with `runs_on: computer` cannot list `secrets`, and gets only the person’s own [service keys](21-outside-services.md#services-that-use-a-key). One that needs a secret calls a lambda on the host that has it.
- **No collections that only lambdas write**: it cannot be listed under `written_by`, because the person could skip its rules.
- **No extra rights**: its call key reaches only what the lambda’s `config.yaml` and the person’s own rights allow, and ends with the call.
- **Its own key is small**: the helper’s key can only collect that person’s jobs, packages and helper updates, and send back results.

## What the person does not have to trust

A compromised host could send bad code to every linked computer. This is the biggest risk of the feature, and these limit it:

- Code runs only in the sandbox, and reaches only what was approved on that computer.
- **Updates to the helper are signed** with an Ed25519 key that stays on the development machine and is never on the host. The helper refuses an update without that signature, and refuses one older than what it has. `gitPushUpdate.sh` builds and signs the helper (see [below](#getting-a-new-helper-to-the-host)).
- The first install still trusts the host, because the command comes from it.
- A computer approved for end-to-end docs trusts the host with more: bad code there could read the docs that its runs can open. The approval screen says so.

### Getting a new helper to the host

A push carries only source code, so the built helpers travel separately, as the print helper in MastersClosetTracker already does:

1. `gitPushUpdate.sh` builds the helper for each system on the development machine, signs each one and records its SHA-512.
2. It copies them over SSH to a folder on the host’s machine, before the push. The host can only read that folder.
3. The host checks each signature with the public key it was built with, and offers only the ones that pass.

If the build or the copy fails, the script says so and the push still goes. The host then keeps offering the helpers it has. A push that did not change the helper builds and copies nothing.
