# did:stellar v0.1 Method Specification

> This is the normative specification implemented by
> `contracts/did-stellar-registry` and consumed by `@acta-team/orbit-did`.

## Contents

1. DID syntax and identifier generation
2. On-chain data model (`DidRecord`)
3. Contract operations and mutation semantics
4. DID Document construction rules
5. Proof of control protocol
6. Normative test vectors

## 1. DID syntax and identifier generation

A `did:stellar` identifier has the form:

```
did:stellar:<fragment>
```

where `<fragment>` is the lowercase-hex encoding of the arbitrary-length
byte string (`Bytes`) used as the storage key in
`did-stellar-registry`'s persistent storage. This spec does not mandate how
`<fragment>` is generated -- callers (e.g. `@acta-team/orbit-did`) are free
to use, for example, the SHA-256 digest of a fresh keypair's public key, a
random 16/32-byte value, or any other scheme that avoids collisions, since
`register` fails with `AlreadyExists` if the fragment is already taken. What
the contract *does* guarantee is that once registered, a fragment maps to
exactly one `DidRecord` for its entire lifetime (tombstoned, never deleted,
never reassigned).

## 2. On-chain data model

```rust
pub struct DidRecord {
    pub controller: Address,
    pub version: u32,
    pub created_at: u64,
    pub updated_at: u64,
    pub deactivated: bool,
}
```

- `controller`: the Stellar `Address` currently authorized to mutate this
  DID (via `require_auth()`).
- `version`: monotonically increasing counter, incremented by `update` and
  `transfer_controller` (not by `deactivate` -- see §3.4). Used for
  optimistic concurrency in `update`.
- `created_at` / `updated_at`: ledger close time (`env.ledger().timestamp()`,
  Unix seconds) at creation and last mutation, respectively.
- `deactivated`: tombstone flag. Once `true`, all further mutation fails
  with `AlreadyDeactivated`; the record remains readable.

v0.1 intentionally ships without verification methods, service endpoints, or
other DID Document fields beyond `controller` -- those are expected in a
future minor version, and `update`'s semantics (§3.2) are designed so that
adding them does not require a breaking change to this contract's API.

## 3. Contract operations and mutation semantics

All operations are implemented by `contracts/did-stellar-registry/src/lib.rs`.
Every mutating operation calls `Address::require_auth()` on the relevant
controller address -- Soroban has no `msg.sender` equivalent, so this is the
sole authorization mechanism; there is no separate "caller" parameter to
compare against a stored value.

### 3.1 `register(controller, fragment) -> DidRecord`

- Requires `controller`'s authorization.
- Fails `AlreadyExists` if a record already exists at `fragment`.
- Writes `DidRecord { controller, version: 0, created_at: now, updated_at:
  now, deactivated: false }`.
- Emits `("did_registry", "register")` with `fragment` as the event body.
- Extends the entry's TTL (see §3.5).

### 3.2 `update(fragment, record)`

- Requires the *currently stored* controller's authorization (not the
  controller embedded in the `record` argument -- see below).
- Fails `NotFound` if `fragment` has no record, `AlreadyDeactivated` if
  tombstoned.
- Fails `VersionConflict` unless `record.version` exactly equals the
  currently stored `version`.
- **Does not** take `controller`, `created_at`, or `deactivated` from the
  input `record` -- those three fields are always preserved from the
  existing stored record, regardless of what the caller passes. Only
  `version` (incremented by 1) and `updated_at` (set to now) actually
  change as a result of this call in v0.1.

  Rationale: allowing `update` to silently change `controller` or
  `deactivated` would create an unaudited, duplicate path to the same
  effect as `transfer_controller`/`deactivate`, undermining the point of
  having dedicated operations with their own events and semantics. Once a
  future version adds DID Document fields (verification methods, service
  endpoints) to `DidRecord`, `update` is the mechanism for changing *those*
  under optimistic concurrency; it is not a general-purpose record
  replacement.
- Emits `("did_registry", "update")` with `fragment` as the event body.

### 3.3 `transfer_controller(fragment, new_controller)`

- Requires the current controller's authorization.
- Fails `NotFound` / `AlreadyDeactivated`.
- Sets `controller = new_controller`, increments `version`, sets
  `updated_at = now`.
- Emits `("did_registry", "transfer_controller")` with `fragment` as the
  event body.

### 3.4 `deactivate(fragment)`

- Requires the current controller's authorization.
- Fails `NotFound` / `AlreadyDeactivated` (deactivation is one-way; calling
  it twice is an error, not a no-op).
- Sets `deactivated = true`, `updated_at = now`. **Does not** increment
  `version` -- deactivation is a lifecycle-state flip, not a content
  revision, so `version` continues to reflect how many times the DID's
  content has actually changed.
- The record is a tombstone, not a deletion: `get` continues to return it
  (with `deactivated: true`) for the DID's entire remaining existence.
  Resolvers/SDKs decide how to render a tombstoned record (e.g. as a DID
  Document with an empty `verificationMethod` list and a
  `deactivated: true` marker, per W3C DID Core convention).
- Emits `("did_registry", "deactivate")` with `fragment` as the event body.

### 3.5 `get(fragment) -> DidRecord`

- Read-only, no authorization required.
- Fails `NotFound` if absent.
- Returns the record exactly as stored, including `deactivated: true` for
  tombstoned DIDs.

### 3.6 Storage TTL

Every mutating operation extends the entry's TTL: once the entry drops
within 30 days of expiring (`threshold`), it is bumped out to roughly 1 year
from that point (`extend_to`), using Soroban's
`Persistent::extend_ttl(key, threshold, extend_to)`. `get` does not extend
TTL (it's a read, and extending TTL on every read would be needlessly
expensive for indexers polling many DIDs).

## 4. DID Document construction rules

A resolver (e.g. `@acta-team/orbit-did`'s resolver package) constructs a
minimal W3C DID Document from a `DidRecord` as follows:

```json
{
  "id": "did:stellar:<fragment>",
  "controller": "did:stellar:<fragment>",
  "verificationMethod": [
    {
      "id": "did:stellar:<fragment>#controller",
      "type": "StellarAddressVerification2024",
      "controller": "did:stellar:<fragment>",
      "blockchainAccountId": "stellar:<network>:<controller-address>"
    }
  ],
  "authentication": ["did:stellar:<fragment>#controller"],
  "assertionMethod": ["did:stellar:<fragment>#controller"]
}
```

If `deactivated == true`, the resolver MUST instead return the DID Core
"deactivated" representation: `verificationMethod`, `authentication`, and
`assertionMethod` are omitted or emptied, and a top-level
`"deactivated": true` is set. `<network>` is the CAIP-2-style network
identifier for whichever Stellar network the registry contract is deployed
on (e.g. `pubnet` or `testnet`); resolvers determine this from which
registry contract ID/network they queried, not from on-chain data (the
registry contract itself is single-network by construction).

## 5. Proof of control protocol

Proving control of a `did:stellar` identifier reduces to proving control of
its current `controller` Stellar account, since that's the sole
authorization credential the contract recognizes:

1. The relying party issues a challenge (a nonce, typically scoped to a
   specific purpose/expiry by the relying party -- out of scope for this
   spec).
2. The holder signs a Soroban authorization entry (or, for a classic
   Stellar account controller, a transaction/`SEP-10`-style signed payload)
   that resolves to `controller.require_auth()` succeeding against a
   contract invocation referencing the challenge -- in practice, the
   simplest proof is simply invoking `did-stellar-registry.get(fragment)`
   through a signed simulation, or (more robustly, matching Stellar's
   existing web-auth convention) a `SEP-10`-style challenge transaction where
   the `controller` address is the signer.
3. The relying party independently calls `get(fragment)` against the
   registry and checks that the returned `controller` matches the address
   that produced the signature in step 2, and that `deactivated == false`.

Because the registry is the single source of truth for `controller`, and
`transfer_controller`/`deactivate` are the only ways that value changes,
proof of control is always reducible to "can this address currently
`require_auth()` as the on-chain `controller`" -- there is no separate
signing key or key-rotation concept at the DID layer in v0.1.

## 6. Normative test vectors

The following scenarios are normative (i.e. any conformant `did-stellar`
registry implementation must produce these outcomes) and are exercised by
`contracts/did-stellar-registry/src/test.rs`:

| # | Scenario | Expected outcome |
|---|---|---|
| 1 | `register(controller, fragment)` on a fresh fragment | `DidRecord { controller, version: 0, deactivated: false, created_at == updated_at }` |
| 2 | `register` again on the same `fragment` | Fails `AlreadyExists` (error code 1) |
| 3 | `register` without `controller`'s authorization | Host rejects the invocation (authorization failure) |
| 4 | `update(fragment, record)` with `record.version` equal to stored version | `version` increments by exactly 1, `updated_at` advances, `controller`/`created_at`/`deactivated` unchanged regardless of what `record` contained for those fields |
| 5 | `update` with a stale `record.version` | Fails `VersionConflict` (error code 5) |
| 6 | `transfer_controller(fragment, new_controller)` | `controller == new_controller`, `version` increments, subsequent mutations require `new_controller`'s auth |
| 7 | `deactivate(fragment)` | `deactivated == true`, `version` unchanged, `updated_at` advances |
| 8 | `deactivate` on an already-deactivated DID | Fails `AlreadyDeactivated` (error code 4) |
| 9 | Any mutating op on a nonexistent `fragment` | Fails `NotFound` (error code 2) |
| 10 | `get(fragment)` on a deactivated DID | Returns the record with `deactivated: true` (tombstone remains readable, not deleted) |
