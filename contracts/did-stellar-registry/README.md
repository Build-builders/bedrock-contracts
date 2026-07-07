# did-stellar-registry

On-chain registry for the `did:stellar` decentralized identifier method (v0.1).

See `docs/did-spec/did-stellar-v0.1.md` at the repo root for the full method
specification (DID syntax, DID Document construction rules, proof-of-control
protocol). This document covers the contract's ABI as actually implemented.

## Storage

Each DID's `DidRecord` is stored in **persistent storage**, keyed directly by
its `fragment` (`Bytes`). There is no separate index/admin state -- every
entry is independent.

```rust
pub struct DidRecord {
    pub controller: Address,
    pub version: u32,
    pub created_at: u64,
    pub updated_at: u64,
    pub deactivated: bool,
}
```

Every write (`register`/`update`/`transfer_controller`/`deactivate`) bumps
the entry's TTL: extended once it drops within 30 days of expiring, out to
roughly 1 year from the point of the bump.

## Functions

| Function | Auth | Description |
|---|---|---|
| `register(controller, fragment)` | `controller` | Create a new DID. Fails `AlreadyExists` if `fragment` is taken. |
| `update(fragment, record)` | current `controller` | Optimistic-concurrency touch; see below for exactly what it mutates. |
| `transfer_controller(fragment, new_controller)` | current `controller` | Reassign control of a DID. |
| `deactivate(fragment)` | current `controller` | Permanently tombstone a DID. |
| `get(fragment)` | none (read-only) | Return the current `DidRecord`, including `deactivated: true` for tombstoned DIDs. |

### Authorization model

All mutating functions gate access by loading the DID's stored `controller`
address and calling `Address::require_auth()` on it -- Soroban has no
`msg.sender` equivalent, so this is the only mechanism available given the
functions don't take a separate "caller" parameter. The host rejects the
invocation before any contract logic runs if the invoker isn't authorized as
that specific address.

### `update` semantics

`update` takes a full `DidRecord` and enforces optimistic concurrency:
`record.version` must equal the currently stored version exactly, or the call
fails with `VersionConflict`. However, `controller`, `created_at`, and
`deactivated` are **not** taken from the input -- they are always preserved
from the existing stored record. This is intentional: it stops the generic
`update` path from being used to bypass the dedicated, separately-audited
`transfer_controller` and `deactivate` operations. For v0.1 there are no
other mutable DID Document fields, so in practice `update` only advances
`version` and `updated_at`; it exists so that future fields (verification
methods, services) get a concurrency-safe write path without a contract
upgrade.

`deactivate` bumps `updated_at` but **not** `version` (it's a tombstone flag
flip, not a content revision).

## Events

All mutating functions publish an event with topics `("did_registry",
"<action>")` and the `fragment` (or `fragment` plus relevant data) as the
event body, where `<action>` is one of `register`, `update`,
`transfer_controller`, `deactivate`.

## Errors

| Code | Error | Raised by |
|---|---|---|
| 1 | `AlreadyExists` | `register`, when `fragment` is already registered |
| 2 | `NotFound` | any function, when `fragment` has no record |
| 3 | `NotController` | reserved; not currently raised directly -- see note below |
| 4 | `AlreadyDeactivated` | `update`, `transfer_controller`, `deactivate` on a tombstoned DID |
| 5 | `VersionConflict` | `update`, when `record.version` doesn't match the stored version |

`NotController` is defined for forward compatibility but not reachable
through the current entry points: because every mutating function's only
caller parameter *is* the address being authorized (there's no separate
"acting as" argument to compare against), an unauthorized caller is rejected
by the Soroban host's own auth check (a generic authorization failure)
before the contract's error-returning logic would ever get a chance to raise
`NotController`.

## Tests

38 tests in `src/test.rs` covering the happy path, every error branch above,
auth enforcement (including wrong-signer rejection via
`soroban_sdk::testutils::MockAuth`), and multi-DID/lifecycle integration
scenarios. See `docs/internal/remaining-work.md` for the note on test-count
drift from the root README's original 58-test estimate.
