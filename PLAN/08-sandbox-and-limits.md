# Sandbox and limits

## Sandbox and network

Each lambda runs walled off in a sandbox, and the sandbox is a pluggable runner. The host only asks a runner to run something; Firecracker microVMs are the default runner, and any part can be swapped out. Firecracker is the AWS VM manager behind Lambda, written in Rust on KVM; a VM boots in about 125 ms with a few MB of overhead. Our own test came close to that (see [Firecracker in Docker](#firecracker-in-docker)).

- The runner is set per host, with an override in `config.yaml`. Other runners (gVisor, plain containers, a local process for testing) plug into the same interface.

* Firecracker gives a real hardware VM boundary. Its jailer also locks down the VM process.
* Run the host in a Docker container first. Bare metal fits better once it has a machine of its own (Linux with KVM, virtualization on in BIOS).
* **First machine**: the first version shares the current deployment computer with the live apps. It has KVM, 8 threads and 32 GB of memory, but its main disk is 80% full with 88 GB free (Dec 17, 2026), so the project is capped at about 20 GB. Its second drive, mounted at `/mnt/storage`, is unstable and not used: reads and writes on it stalled 20 times in one night. So the top-level `config.yaml` sets a ceiling on the memory and CPU all sandboxes use together, and on the size of the image cache. When the cache is full, the least recently used images go first, never a live version or the last good one. A machine of its own can come later.
* Fresh lambdas get a new sandbox per call. Warm lambdas keep their sandbox between calls from the same user. Both start faster from ready sandboxes (see [Keeping lambdas warm](#keeping-lambdas-warm)).
* The sandbox image is built from the lambda’s Dockerfile, or is the default base image. The build runs inside a throwaway VM, never with the machine’s own Docker (see [Building images](#building-images)), and Firecracker boots the result as the VM’s disk.
* Local disk is temp scratch only, optional in `config.yaml`. It is gone when the sandbox stops.
* Lambdas reach only hosts allowed in their `config.yaml`. All outbound traffic goes through an egress proxy that checks the hostname, because firewalls see only IPs. A VM has no network card: its only way out is vsock to the proxy, so there is nothing to get around. The proxy carries HTTP and HTTPS only.

### Firecracker in Docker

Tested on the first machine on Dec 17, 2026, with Firecracker 1.18.0 and a 6.1 guest kernel. The test lambda was a small Python `main`, built from a Dockerfile into the VM's disk and called over vsock. Each VM had 1 CPU and 128 MB, and the container was limited to 2 CPUs and 1 GB.

- **Permissions**: the container needs only `/dev/kvm` and the `kvm` group. It ran as a normal user with every capability dropped, no new privileges, a read-only disk and no network. It must never be given the Docker socket, because that would give it control of the live apps.

| Start | VM ready | Start to answer |
| --- | --- | --- |
| First settings | 627 ms | 780 ms |
| Tuned (serial console and keyboard checks off) | 116 ms | 269 ms |
| From a snapshot | 6 ms | 168 ms |

- These are medians of 10 runs. Python takes about 125 ms of each answer to start by itself, so a lambda that is already started in a ready sandbox or a snapshot should skip that part too.
- One VM used about 60 MB after a call, and five used 288 MB together.
- **Not tested yet**: the jailer, which may need more permissions, and a snapshot with the lambda already started.

### Building images

Tested on the same machine on the same day. A Dockerfile with a Python base image, a package install and copied files was built inside a throwaway VM. The finished disk then started in a second VM and answered a call.

- **Permissions**: the same as above, plus outbound network for the container, which the proxy needs. There was no Docker socket and no extra capability.
- **The builder**: buildah runs as root inside the VM, with chroot isolation and overlay storage on a scratch disk. The VM had 2 CPUs and 1 GB of memory.
- **The proxy**: the base image and the package both came through it. Requests to a host that was not on the list got 403, and connections that skipped the proxy failed.

| Step | Result |
| --- | --- |
| First build, from VM start to finished disk | 7.1 s |
| Second build, with the base image already there | 5.1 s |
| Finished disk | 120 MB, of which 65 MB is really used |

What the real one needs:

- **The right time**: the VM has no clock, so the host passes in the time. Without it, HTTPS fails.
- **Allowed hosts for builds**: Docker Hub and Alpine each used a different download address than expected, and these change over time. The list is a setting, and the proxy’s log shows what was refused.
- **The proxy looks up names itself** and refuses private addresses, so a build cannot reach other things on the local network.
- **Not tested yet**: large images, several builds at once, and limits on how long or how much a build may download.

### Keeping lambdas warm

The host learns which lambdas are used most, and when, and keeps those ready. This is counting and timing, not machine learning.

- **Ready sandboxes**: the lambda is started and waiting, but has not handled a call or seen anyone’s data, so it can take the first call from any user. After that call, a fresh lambda’s sandbox is thrown away and a warm lambda’s belongs to that user.
- **What it learns**: for each lambda, the time between calls, how long it takes to start, and how much memory it uses. Recent calls count more, so old habits fade.
- **How long to keep one ready**: long enough to cover about 95% of that lambda’s usual gaps between calls, up to a maximum. A new lambda with no history gets 10 minutes after its last call. If the gaps are too long to be worth it, none is kept and the next call starts cold.
- **Starting early**: for a scheduled run or a steady pattern, such as every weekday at 9, the host starts one shortly before.
- **When memory runs short**: the host first drops used sandboxes that are idle, then the ready ones worth least. Worth is how often the lambda is called, times how long it takes to start, divided by its memory.
- **Used sandboxes** stay for 5 minutes after that user’s last call by default.
- **Override**: `config.yaml` can say always ready or never ready. Always ready counts against the owner’s limits.
- **Snapshots (optional, later)**: Firecracker can save a started sandbox to disk and restore it much faster than a cold start. A snapshot is only taken before the first call, so it holds no one’s data. Each restored copy needs new randomness and the right time before it runs. Snapshots use disk, so they count toward the image cache ceiling.

## Users, limits and secrets

The host is multi-user, and portal-style management is built into its main interface, not a separate project portal. It has nested instances, apps and groups. Users can be transferred and things shared, also across instances, and each of these is configurable per item. Users and sign-in links come from the go-webserver template, and each user's repos hang off their account. Lambdas, pages and collections stand alone inside an instance, and an app is only a list that points to pages and lambdas, so any of them can be reused in several apps.

- Each user has limits (memory, running lambdas). The owner or instance admin sets the defaults. A `config.yaml` can ask for more, but never past the user's cap.
- CPU, disk, call rate and job queue length are capped too. When the machine is full, calls wait in a fair queue per user, then get 429, so one busy app cannot starve the rest.
- Secrets (API keys and the like) use the lambda-only mode: host-readable, each with its own key, opened only by the lambdas listed.
- Logs and output are kept by the host and viewable there. Each `config.yaml` caps how long they are kept.
