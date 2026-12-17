# Access and sharing

## Access modes

Encryption alone decides only who can read. Write rights come from signatures: each change is signed with the writer’s Ed25519 key, and the host and every device reject a change whose signer has no write right on that doc. People sign with their device key.

### Signed device and access lists

The host stores two kinds of list but cannot change them without being noticed. The rule is: **the host can refuse access by itself, but it can never add any to an end-to-end doc.**

- **Device list, one per user**: the devices and public keys that belong to that person. The first device starts the list, and each later device is added by a signature from one already on it, or from the recovery key. The user’s public key is signed the same way.
- **Access list, one per doc or group**: who the members are, what each may do (read, write, append, manage), any expiry, and which lambdas may write. The creator’s device signs the first version. Each change is signed by the device of a member with the manage right.
- **Order**: each version has a number and the hash of the one before it, so an entry cannot be dropped or slipped in. Devices remember the newest version they have seen and warn if they get an older one.
- **Checks**: before accepting a change to a doc, the host and every device check the signature, that the device is on the writer’s device list, and that the writer had the right on the access list. Before wrapping a key for someone, a device checks that person’s device list first.
- **Giving a doc away**: the owner can make someone else the owner of a doc, a set of docs, or a file that stands on its own. The same step shares it with that person if they could not open it yet. The old owner keeps access only if they ask to. For an end-to-end doc, the owner’s device signs the change and wraps the key.
- **Removing yourself**: anyone can take themselves off a doc that was shared with them, and this is the one change that needs no manage right. An owner gives the doc away first. Someone who has the doc through a group leaves the group instead.
- **Removing** takes effect on the host at once, even when no member’s device is online. The signed list is updated when one next is.
- **Recovery with host escrow**: a person who lost every device and the recovery key starts a new device list. The owner’s device signs a recovery statement that links it to the old one, and only where escrow is on. Other members’ devices show it as a key change.
- **Host-readable docs** use the same lists. There they give a record but not proof against the host, because the host holds the doc key and the lambdas’ signing keys.

### Lambda write rights

**Lambdas** have no device, so each lambda has its own Ed25519 key in each instance, sealed with the instance root key. The host signs a lambda’s changes with it, and each change names the lambda and who started the call.

- On a host-readable doc, a lambda can write only what its caller can write, except lambda-only docs that list it. For a schedule or trigger, that is the person who made it.
- On an end-to-end doc, a member must also give that lambda write right on the doc, in a grant signed by the member’s device. The grant is an entry on the doc’s access list. A page asks for it with a verb, and the member can take it back the same way.

### Modes

| Mode | What the person holds | How it is enforced |
| --- | --- | --- |
| Read and write | Doc key + write right | Signature checked on every change |
| View only | Doc key, no write right | Can read; changes are rejected by the signature check |
| View link (no account) | A link ID in the path. For an end-to-end doc, also the doc key in the URL fragment (after `#`), which browsers never send to the server | Read-only. For an end-to-end doc, the host sees only the link ID, and revoking the link gives the doc a new key |
| Drop box (write only; end-to-end docs only, since on a host-readable doc a lambda does this) | The doc’s public key only (the doc has its own key pair) | Can seal new entries to the doc with the hybrid sealed box, but cannot read anything; only members open them. Closing the box stops new entries, and the ones already there stay |
| Append only | Doc key + append right | Can only use the `add to a list` verb. The host and devices reject edits or deletes of existing entries |
| Time-limited share | Doc key + expiry | The host stops serving after the expiry and the doc gets a new key. Anything already downloaded stays readable |
| Lambda only | No person holds the key; host wrap only | A host-readable doc that only listed lambdas can open, for example secrets |

- A key once given cannot be taken back from what was already read. Revoking means the host stops serving at once, and the doc gets a new key the next time it is written. On an end-to-end doc, only a member’s device can make that key.
- Each mode is set per doc or per share, and a group can set a default.
