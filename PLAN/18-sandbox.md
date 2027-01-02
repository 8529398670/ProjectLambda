# Sandbox

## Sandbox and network

Each lambda runs walled off in a sandbox, and the sandbox is a pluggable runner. The host only asks a runner to run something; Firecracker microVMs are the default runner, and any part can be swapped out. Firecracker is the AWS VM manager behind Lambda, written in Rust on KVM; a VM boots in about 125 ms with a few MB of overhead. Our own test came close to that (see [Firecracker in Docker](#firecracker-in-docker)).

- The runner is set per host, and a lambda with a `main.wasm` or a `main.js` always has [the one for WebAssembly](#the-webassembly-runner). Other runners (gVisor, plain containers, a local process for testing) plug into the same interface.

* **The local process runner is not a sandbox.** It starts `main` as an ordinary process of the host’s own user, which could read `secret.key` and the databases. It is for development, and for [step 1](26-build-order-and-later.md#1-smallest-working-host), where the host runs only code from its own repo on throwaway data. The host says so each time it starts with it.
* Firecracker gives a real hardware VM boundary. The VM process itself is locked down too: by its container in Docker (see [Around the VM](#around-the-vm)), and by Firecracker’s jailer on bare metal.
* Run the host in a Docker container first. Bare metal fits better once it has a machine of its own (Linux with KVM, virtualization on in BIOS).
* **First machine**: the first version shares the current deployment computer with the live apps. It has KVM, 8 threads and 32 GB of memory, but its main disk is 70% full with 132 GB free (Dec 23, 2026), so the project is capped at about 20 GB until the existing apps move in, when it [gets more](26-build-order-and-later.md#room-on-the-disk). Its second drive, mounted at `/mnt/storage`, is unstable and not used: reads and writes on it stalled 20 times in one night. So the host’s `config.yaml` sets a ceiling on the memory and CPU all sandboxes use together, on the size of the image cache, and on all the disk the host uses (see [When the disk fills up](09-data.md#when-the-disk-fills-up)). When the cache is full, the least recently used images go first, never a live version or the last good one. A machine of its own can come later.
* Fresh lambdas get a new sandbox per call. Warm lambdas keep their sandbox between calls from the same user. [Always-on lambdas](17-calls-and-jobs.md#always-on-lambdas) keep one for as long as they are switched on. The first two start faster from ready sandboxes (see [Keeping lambdas warm](#keeping-lambdas-warm)).
* The sandbox image is built from the lambda’s Dockerfile, or is the default base image. The build runs inside a throwaway VM, never with the machine’s own Docker (see [Building images](#building-images)), and Firecracker boots the result as the VM’s disk.
* The only disk a lambda can write to is temp scratch, optional in `config.yaml`, and the new disk while it builds a [dataset](09-data.md#datasets). A finished dataset is attached read-only. Scratch is gone when the sandbox stops, and it is always encrypted with a key that only the VM has, so nothing of a private file can be read on the machine’s disk.
* Lambdas reach only hosts allowed in their `config.yaml`. One that only fetches can be allowed [any public site](#any-public-site). All outbound traffic goes through an egress proxy that checks the hostname, because firewalls see only IPs. The proxy looks up names itself and refuses private addresses, for running lambdas, builds and [outgoing webhooks](05-contract.md#on-every-call), so none of them can reach the live apps or anything else on the local network. The owner can allow a private address in the host’s `config.yaml`. A VM has no network card: its only way out is vsock to the proxy, so there is nothing to get around. The proxy carries HTTP, HTTPS and WebSocket only. For HTTPS it also compares the name that the connection itself asks for, because many sites can share one address.

### Any public site

Some work starts from an address that nobody can list ahead of time, such as a picture or video that a person pastes a link to, or a server that talks to every other server of its kind. For that, a lambda can say `allowed_hosts: any`. It then reaches every public site, and in return it gets nothing that is worth carrying out:

- **It is a small lambda that only fetches.** It cannot list collections, datasets, secrets, connected accounts or other lambdas, and the check before a release refuses one that does. It is never given a doc key, and its context leaves out who is calling.
- **What it can do**: use its input, save new files into the one doc that the caller names, without seeing that doc, and read those back, use its scratch disk, log, report progress, save its place in a job, and return a result. The lambda or page that called it does the rest. A request that needs a signature is signed by the caller, which has the key, and passed in finished.
- **Who can call it**: pages and lambdas that list it, for a person or their key, a schedule, a trigger or an always-on lambda. Never a view link or a [public endpoint](21-outside-services.md#public-endpoints), not even through another lambda, or strangers could use the host to send requests to others. A public endpoint saves a doc, and a trigger does the fetching.
- **Only the public internet**: ports 80 and 443. Private addresses are refused as for every lambda. So are the public address of the network the host is in, and the IPv6 networks of its machine, because a device at home can have a public IPv6 address. That holds for named sites too. The host asks Cloudflare for its public address once an hour.
- **Limits**: 2 calls at a time, each with at most 4 GB of downloads and 20 connections.
- **Not for everything**: it runs in a VM on the host, not on a person’s computer, and cannot be always on. A page cannot use `any`, because a page can read docs.

The site sees the address of the host’s network, as with every request that a lambda makes.

### Firecracker in Docker

Tested on the first machine on Dec 17, 2026, with Firecracker 1.18.0 and a 6.1 guest kernel. The host uses newer ones of both (see [step 3](steps/3.md#the-virtual-machine)). The test lambda was a small Python `main`, built from a Dockerfile into the VM's disk and called over vsock. Each VM had 1 CPU and 128 MB, and the container was limited to 2 CPUs and 1 GB.

- **Permissions**: the container needs only `/dev/kvm` and the `kvm` group. It ran as a normal user with every capability dropped, no new privileges, a read-only disk and no network. It must never be given the Docker socket, because that would give it control of the live apps.

| Start | VM ready | Start to answer |
| --- | --- | --- |
| First settings | 627 ms | 780 ms |
| Tuned (serial console and keyboard checks off) | 116 ms | 269 ms |
| From a snapshot | 6 ms | 168 ms |

- These are medians of 10 runs. Python takes about 125 ms of each answer to start by itself, so a lambda that is already started in a ready sandbox or a snapshot should skip that part too.
- One VM used about 60 MB after a call, and five used 288 MB together.

#### Around the VM

Firecracker’s [jailer](https://github.com/firecracker-microvm/firecracker/blob/main/docs/jailer.md) sets up its own walls, and needs extra permissions to do it. In Docker the container already is that wall, so the jailer is not used there, and the container keeps no permissions beyond `/dev/kvm`. Inside it, each Firecracker process gets a smaller wall of its own from the kernel, with Landlock, which needs no permissions:

- **Two containers**: the host runs in one, and the VMs in another, the **runner**. They share only a folder with two sockets, one for each direction. The VM disks are in a folder that only the runner opens. `secret.key`, the `config.yaml` files and the databases are never in the runner’s container, and only it has `/dev/kvm`.
- **Public sites are apart from both.** A third container [serves them](21-outside-services.md#the-site-server). It shares one folder with the host, which it can only read, and nothing with the runner.
- **What the runner has**: every capability dropped, no new privileges, a read-only disk, a normal user, and no network. Traffic goes over the socket to the egress proxy, which runs beside the host. Firecracker’s own filter on system calls stays on, as it is by default.
- **What each Firecracker process has**: Landlock lets it open only its own folder, its own disks, the parts that every VM starts from, and `/dev/kvm`. It cannot send a signal to another process. The whole wall needs Linux 6.12. An older kernel keeps as much of it as it knows, down to nothing without Landlock, and then the runner’s log has a warning each time the runner starts. The program that makes disks from the files of a build has such a wall too, and can write only the one disk.
- **If code ever broke out of its VM**, it would be in a container with no keys, no network and no way to the live apps, and could not open the disks of other VMs. It could still connect to the sockets of the link and of the other VMs, because Landlock has no rule for sockets with a path in the kernel used here. That gives it nothing: the link wants [the host’s pass](steps/3.md#the-link), and the socket of a VM takes only the process of that VM. What stays is the kernel itself, which the container shares with the machine.

### Building images

Tested on the same machine on the same day. A Dockerfile with a Python base image, a package install and copied files was built inside a throwaway VM. The finished disk then started in a second VM and answered a call.

- **Permissions**: the same as above, plus outbound network, which only the proxy needs. There was no Docker socket and no extra capability.
- **The builder**: buildah runs as root inside the VM, with chroot isolation and overlay storage on a scratch disk. The VM had 2 CPUs and 1 GB of memory.
- **The proxy**: the base image and the package both came through it. Requests to a host that was not on the list got 403, and connections that skipped the proxy failed.

| Step | Result |
| --- | --- |
| First build, from VM start to finished disk | 7.1 s |
| Second build, with the base image already there | 5.1 s |
| Finished disk | 120 MB, of which 65 MB is really used |

What the real one needs:

- **The right time**: the VM’s kernel reads the clock of the machine under it (KVM’s own clock), so nothing has to be passed in. Without the right time, HTTPS fails. The tests check it.
- **Allowed hosts for builds**: Docker Hub and Alpine each used a different download address than expected, and these change over time. The list is a setting, and the proxy’s log shows what was refused.
- **Limits**: one build at a time, and each gets at most 10 minutes, 2 GB of downloads and 4 GB of disk. All are settings. A build that goes past one stops, the owner is told which one it was, and the last good version keeps running.

### Keeping lambdas warm

The host learns which lambdas are used most, and when, and keeps those ready. This is counting and timing, not machine learning.

- **Ready sandboxes**: the lambda is started and waiting, but has not handled a call or seen anyone’s data, so it can take the first call from any user. After that call, a fresh lambda’s sandbox is thrown away and a warm lambda’s belongs to that user.
- **What it learns**: for each lambda, the time between calls, how long it takes to start, and how much memory it uses. Recent calls count more, so old habits fade.
- **How long to keep one ready**: long enough to cover about 95% of that lambda’s usual gaps between calls, up to a maximum. A new lambda with no history gets 10 minutes after its last call. If the gaps are too long to be worth it, none is kept and the next call starts cold.
- **How many to keep ready**: enough for about 95% of the times that calls to that lambda overlapped, up to 5 by default. One that is taken is replaced right away, while the lambda is still busy. A new lambda with no history gets one.
- **Calls with doc keys count most here.** They can never reuse a sandbox, even for a warm lambda, and end-to-end docs are the default. So each one takes a ready sandbox, and the host counts these calls when it works out how many to keep. It is still a sandbox that has handled no call, and it is thrown away afterwards.
- **Starting early**: for a scheduled run or a steady pattern, such as every weekday at 9, the host starts one shortly before.
- **When memory runs short**: the host first drops used sandboxes that are idle, then the ready ones worth least. Worth is how often the lambda is called, times how long it takes to start, divided by its memory.
- **Used sandboxes** stay for 5 minutes after that user’s last call by default.
- **Override**: `config.yaml` can say always ready, which means at least one, or never ready. Always ready counts against the owner’s limits.
- **Snapshots (optional, later)**: Firecracker can save a started sandbox to disk and restore it much faster than a cold start. A snapshot is only taken before the first call, so it holds no one’s data. Each restored copy needs new randomness and the right time before it runs. Snapshots use disk, so they count toward the image cache ceiling. The host tries a new snapshot once before using it, and if the lambda does not answer from it, keeps a ready sandbox for that lambda instead.

### The WebAssembly runner

A lambda with a `main.wasm` or `main.js` runs here, on the host or on [a person’s own computer](20-on-your-computer.md). Both use the same code.

- **The runtime** is [Wasmtime](https://docs.wasmtime.dev/), written in Rust like the host, so it is built in.
- **JavaScript** runs in the QuickJS engine, compiled to WebAssembly, so it is inside the same sandbox.
- **What it reaches**: only the verbs it is given (see [How it calls the host](#how-it-calls-the-host)). It has no disk and no network of its own. Outbound requests are a verb, checked against `allowed_hosts`.
- **No mounted folders**: Wasmtime can give a sandbox a folder, but the runner never does. A file is reached only through a verb, so there is one place that checks it.
- **Limits**: memory has a ceiling for each run. A timeout or a cancel stops the code, which Wasmtime does only when epoch interruption is on, so the runner always turns it on.
- **On the host**, it runs in a process of its own with no access to the host’s keys or data, because this sandbox is software and not a VM. An owner who wants the VM boundary can use a `main` in Firecracker instead.

#### How it calls the host

A lambda in a VM posts to a local address. There is no network here, so the runner gives the code a few functions instead. The request and the answer are the same JSON and the same envelope, so every verb works alike on both runners.

- **Input and result**: JSON on stdin and stdout, without the address and the key of the call, and logs on stderr, through WASI preview 1, which every common compiler can target. The runner gives a clock and randomness, and answers any request for a file or a socket with an error.
- **For `main.wasm`**, the runner offers one import module, `lambda_host`:

| Function | What it does |
| --- | --- |
| `start(ptr, len) -> id` | Sends one request: a line of JSON that names the verb, then raw bytes if the verb takes a file |
| `wait(id) -> len` | Waits for the next part of the answer and returns its length. A normal answer has one part, and a stream has one for each event. 0 means there is no more, and an `id` of 0 waits for whichever request answers first |
| `which() -> id` | Says which request the last part belongs to |
| `read(ptr, len) -> len` | Copies that part into the lambda’s memory, in pieces if it is large |
| `pause(id, on)` | A wait for whichever request answers first passes this one over, until it is called with 0. So a file that nobody reads yet does not fill the memory |
| `stop(id)` | Gives up on a request |

- **For `main.js`**, the same thing is an object, `host`: `await host.call(verb, input)`, `for await` over `host.stream(verb, input)`, and `host.fetch(url, options)` for the hosts in `allowed_hosts`. The file exports one function, which takes the input and the context and returns the result. Files in the package, shared folders included, load with a normal `import`. There is no DOM and nothing from Node.
- **Several at once**: a lambda can start many requests and wait for them together. Its own code runs on one thread.
- **It stays the same**: functions are only ever added, as with the wire format.
