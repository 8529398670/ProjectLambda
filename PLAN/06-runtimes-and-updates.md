# Runtimes and updates

## Runtimes and dependencies

Each lambda brings its own dependencies inside its image: in its folder, or installed by its `Dockerfile`. The host never installs packages for a language. Image layers are cached by content hash, so lambdas with the same base and dependencies share them on disk.

## Updates

The host reads functions from any Git remote (GitHub is the default), and the Git hash is the version and the checksum. Functions get updated again and again, so the host must know what changed.

- Each folder has its own Git tree hash. The host rebuilds only the functions whose hash changed.
- The hash is Git's own, not the Git host’s. Git computes it from file contents, so the host recomputes it after a pull and compares.
- If the remote changed any file, the hashes do not match.

* The host runs the latest commit by default. A `config.yaml` can pin a lambda to an older commit.
* The host learns of new commits by a push webhook from the Git host, by polling on a timer, or both. Each is configurable per repo.
* Users add repos through a page on the host or by API. Private repos need an access token for that Git host. It is a **host-only secret**: sealed with a subkey of the instance root key, used only by the host to fetch that repo, and never shown again or given to any page or lambda. It should be read-only and limited to that repo where the Git host allows it.

### Safe releases

- Dockerfile builds run inside a throwaway sandbox with limits on time, memory and network, never directly on the host. A build runs code from the repo (see [Building images](08-sandbox-and-limits.md#building-images)).
- Every page and lambda has its own live version. A new version takes traffic only after it builds and passes its health check. If it fails, the last good version keeps running and the owner is notified.
- The health check runs the lambda with the sample input under `health` in its `config.yaml`, which must be safe to run at any time. With no sample, the host only checks that the image builds and `main` can be run, so a lambda is never called by surprise.
- A page has no code to run on the host, so its check is that `index.html` is there, its `config.yaml` is valid and the lambdas it lists exist.

#### What goes live together

One broken lambda must not hold back the rest of the repo, and a page must not go live ahead of a lambda change it needs. So the host releases a commit in **sets**, not all at once.

- **A set** is the changed pages and lambdas in one commit that call each other, worked out from the lists in their `config.yaml` files. A changed piece that no other changed piece calls, and that calls none, is a set of its own.
- **A set goes live together, or not at all.** If one piece fails, the whole set stays on its last good versions. Every other set goes live as normal.
- **The owner is told** which piece failed and which ones are waiting for it. The waiting ones are already built, so they go live as soon as a later commit fixes the broken one.
- **Example**: a commit changes the page `todo-board`, the lambda `add-card` it calls, and the unrelated lambda `send-report`. If `add-card` fails, `todo-board` waits with it and `send-report` goes live.
- **Older callers**: a page that did not change, is already open in a browser, or is in another repo will call the new lambda with the old input. So a lambda follows the same rule as the host: it adds fields, and never renames, removes or changes the meaning of one.
- **Rolling back**: one click returns a page or lambda to any earlier commit that is still cached. The host lists what was released in the same set and offers to roll it back too.
- **Staying back**: a piece that is rolled back or pinned stays on that version until the owner lets it follow new commits again. It does not hold up its set. The host warns the owner when a new version of something that calls it is about to go live, and the owner can hold that too.

### Updating the host

An update to the host touches every app at once, so it needs its own steps.

- The host takes a backup before each update.
- Running calls finish first, and long jobs stop at a saved point and carry on after the update (see [Long jobs](07-calls-and-contract.md#long-jobs)). New calls get 503 with Retry-After until the host is back.
- If the new version fails its health check, the host goes back to the old version on the same data. Nothing needs converting back (see [Data without versions](05-data-and-encryption.md#data-without-versions)), so the backup is only for data that was damaged.
- Tests for the calling contract run against each new version before it is released, so an update cannot break existing pages or lambdas unnoticed.
