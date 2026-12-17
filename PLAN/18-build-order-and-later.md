# Build order and later

## Build order

Each step works by itself before the next one starts. The wire format, the envelope and the algorithm ID byte are in place from step 1, so later steps add to them and change nothing.

1. **Smallest working host**: sign-in, one instance, one UI page, one lambda on the local process runner, and host-readable docs. Done when the page signs in, calls the lambda, and the lambda reads and writes a doc.
2. **Repos and releases**: import from Git, Dockerfile builds, health check, rollback, renames, daily backups with a restore test, and app export and import for host-readable docs. Building runs only trusted repos until step 3.
3. **Firecracker**: the default runner, the egress proxy, and limits per user. Done when the same tests pass on both runners.
4. **End-to-end encryption**: the key frame, device approval, groups, access modes, recovery keys, export and import of end-to-end docs, then host escrow.
5. **Full management**: several instances, custom domains, catalog, sharing across instances, and alerts.
6. **Moving existing apps**: one app at a time with the temporary tools, starting with the smallest. Each old app stays up until its replacement is checked.

## Later

- WebAssembly for many functions is a goal, but later. It plugs in as another runner.
