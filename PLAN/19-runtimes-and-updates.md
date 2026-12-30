# Runtimes and updates

## Runtimes and dependencies

Each lambda brings its own dependencies inside its image: in its folder, in a [shared folder](02-functions-and-repos.md#shared-code) it lists, or installed by its `Dockerfile`. The host never installs packages for a language. The default base image, for a lambda with no `Dockerfile`, is a small Alpine with Python 3 and its standard library, so a shell or Python script or a static binary runs as it is. Anything else needs a `Dockerfile`. Image layers are cached by content hash, so lambdas with the same base and dependencies share them on disk.

## Updates

The host reads functions from any Git remote (GitHub is the default), and the Git hash is the version and the checksum. Functions get updated again and again, so the host must know what changed.

- Each folder has its own Git tree hash. After a push, the host rebuilds only the functions whose hash changed, or that list a [shared folder](02-functions-and-repos.md#shared-code) whose hash changed.
- The hash is Git's own, not the Git host’s. Git computes it from file contents, so the host recomputes it after a pull and compares.
- If the remote changed any file, the hashes do not match.

* The host runs the latest commit by default. A `config.yaml` can pin a lambda to an older commit.
* The host learns of new commits by a push webhook from the Git host, by polling on a timer, or both. Each is configurable per repo.
* The owner adds repos through a page on the host or by API. Private repos need an access token for that Git host. It goes in the host’s `config.yaml` with the rest of the repo’s settings (see [Keys and tokens](24-config-reference.md#keys-and-tokens)). Only the host uses it, to fetch that repo, and no page or lambda ever gets it. It should be read-only and limited to that repo where the Git host allows it.

### Security updates

A lambda that nobody edits would otherwise keep the same base image and packages forever, security holes included. So the host also rebuilds images on a timer.

- **When**: once a month for each lambda by default, spread out so they do not all build at once. The owner can change how often, and a button rebuilds one or all of them right away.
- **Fresh parts**: a rebuild downloads the base image and packages again instead of using cached layers. The lambda’s own code does not change.
- **Same checks as a release**: the new image goes live only after it builds and passes its health check. If it fails, the current one keeps running and the owner is told. With no sample input, the check only shows that `main` can start, so a sample is worth adding.
- **Going back**: the image from before the rebuild is kept, so one click undoes it.
- **Pinned lambdas are rebuilt too**, because a pin fixes the code, not the base image. A lambda’s `config.yaml` can turn rebuilds off.
- **Exact versions**: a Dockerfile that asks for one exact base image gets the same one every time, so a rebuild cannot patch it. The host points this out.
- Ready sandboxes and snapshots made from the old image are replaced.
- The default base image, the VM’s kernel and Firecracker come with the host, so host updates bring theirs.
- WebAssembly lambdas have no image, so they are not rebuilt. Their runtime comes with the host and the helper.

### Safe releases

- Dockerfile builds run inside a throwaway sandbox with limits on time, memory and network, never directly on the host. A build runs code from the repo (see [Building images](18-sandbox.md#building-images)).
- Every page and lambda has its own live version. A new version takes traffic only after it builds and passes its health check. If it fails, the last good version keeps running and the owner is notified.
- The health check runs the lambda with the sample input under `health` in its `config.yaml`, as the test user in the [test instance](07-people-and-permissions.md#the-test-instance), so it never touches real data. Calls to outside services are real, so the sample must be safe to run at any time. With no sample, the host only checks that the image builds and `main` can be run, so a lambda is never called by surprise.
- **A lambda for a person’s computer** is checked on the host’s own [WebAssembly runner](18-sandbox.md#the-webassembly-runner). There is no folder, device or printer there, so those verbs fail with `not_approved`, and the check is only that the code loads. Once it passes, the host makes the [encrypted package](20-on-your-computer.md#encrypted-until-it-runs) and records its SHA-512. A job already running on a computer finishes on its old version.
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

An update to the host touches every app at once, so it needs its own steps. On the EliteDesk, auto-deploy notices a push and runs the project’s deploy command. It does not take a backup first or undo a failed deploy, so the host’s own deploy command does all of this, in order:

1. **Test** the new version while the old one keeps running. It was built on the development machine and sent before the push, because compiling is hard work for a machine that runs other apps too. The new image answers every example of the calling contract here, so an update cannot break existing pages or lambdas unnoticed. The full tests ran before the push. If anything fails, it stops here and nothing has changed.
2. **Take a backup**, which stays on the machine until a later one has reached Google Drive.
3. **Wait for keyed jobs, with everything else still working.** They cannot be saved, so they get up to 10 minutes to finish, and a new one gets 503 with Retry-After. Ordinary calls, other jobs, schedules and always-on lambdas carry on. Only when that wait is over do running jobs and always-on lambdas stop at a saved point, within 30 seconds, and carry on after the update (see [Long jobs](17-calls-and-jobs.md#long-jobs)). New jobs wait in the queue from then on.
4. **Swap**: from here new calls get 503 with Retry-After. Calls already running get up to 100 seconds to finish, the most any of them may take. Then the old version stops and the new one starts on the same data. The two never run together, because only one can have the data open.
5. **Check** that the new version starts, opens its data, signs in the test user and runs a test lambda in the [test instance](07-people-and-permissions.md#the-test-instance), all within 60 seconds by default. No one else’s calls are let in yet.
6. **Open up, or go back.** If the check passes, calls are let in. If not, the old version starts again on the same data and the owner is told. Nothing needs converting back (see [Data without versions](09-data.md#data-without-versions)).

- **What people see**: apps pause only during the swap and the check. The client library tries each refused call again by itself, with the same idempotency key, so a page waits a moment instead of showing an error. While neither version is running, Cloudflare answers 502, and the client library treats that the same way.
- The old version’s image is always kept, so going back never needs a rebuild.
- Going back never restores the backup, because that would lose newer data. The backup is only for data that was damaged.
- Auto-deploy does not try a failed version again until the next push, which is what we want.
- Auto-deploy handles one app at a time, so a slow host update holds up the others. Every step has a time limit for that reason.

### Updating the helper

The helper on each linked computer checks for a new build soon after it starts, and then every hour. The development machine builds and signs it, because the signing key is never on the host, and [copies it to the host](20-on-your-computer.md#getting-a-new-helper-to-the-host). The helper checks the signature and the SHA-512, waits for its running jobs to finish or save their place, swaps itself and starts again. If the new one does not start and reach the host, it goes back to the old one.
