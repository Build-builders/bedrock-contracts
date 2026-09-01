# vc-vault

Single-tenant Verifiable Credential vault. Each holder owns their own
instance, deployed by `vc-vault-factory`. Manages VC storage, issuance
status, revocation, and cross-vault migration. Issuance is open (anyone may
issue unless denylisted); fees are quoted by the factory at issuance time.

## Construction

```rust
__constructor(owner: Address, factory: Address)
```

Called by `vc-vault-factory` as the constructor argument to
`deployer().deploy_v2(wasm_hash, (owner, factory))`. Sets `admin = owner`
initially (see `set_vault_admin` below for how that can change), records the
deploying factory's address (used for the `quote_fee`/`is_vault`
cross-contract calls below), and initializes the vault as not revoked with
an empty credential set.

## Storage

- **Instance storage**: `Owner`, `Admin`, `PendingAdmin`, `Factory`, `Did`,
  `Revoked`, `PaymentToken`, `NextSeq` -- small singletons.
- **Persistent storage**: `DeniedIssuers` (`Vec<Address>`), `VcIds`
  (`Vec<BytesN<32>>`), and `Vc(id)` per credential. `DeniedIssuers` and
  `VcIds` are unbounded-growth indexes; see
  `docs/internal/remaining-work.md` for the scaling caveat this implies for
  very large vaults.

## Functions

| Category | Function | Auth |
|---|---|---|
| Admin | `nominate_admin(candidate)` | current `admin` |
| Admin | `accept_contract_admin()` | pending candidate |
| Admin | `version()` | none (read-only) |
| Vault | `set_vault_admin(admin)` | **`owner`** (see below) |
| Vault | `set_vault_did(did)` | `admin` |
| Vault | `vault_did()` | none (read-only) |
| Vault | `vault_owner()` | none (read-only) |
| Vault | `deny_issuer(issuer)` / `allow_issuer(issuer)` | `admin` |
| Vault | `revoke_vault()` | `owner` |
| Vault | `list_denied_issuers()` / `denied_issuer_count()` | none (read-only) |
| Credentials | `issue(issuer, credential)` | `issuer` |
| Credentials | `batch_issue(issuer, credentials)` | `issuer` |
| Credentials | `revoke(vc_id)` | credential's `issuer` (not `owner`) |
| Credentials | `push(vc_id, destination_vault)` | `owner` |
| Credentials | `receive_push(source_vault, credential)` | `source_vault` (see below) |
| Credentials | `verify_vc(vc_id)` / `get_vc(vc_id)` / `list_vc_ids()` / `vc_count()` | none (read-only) |
| Payment config | `set_payment_token(token)` | `admin` |
| Payment config | `payment_token()` | none (read-only) |

### Authorization model

As with the other two contracts, there's no `msg.sender` in Soroban and none
of these functions take a separate "acting as" parameter, so every gated
function loads the relevant stored `Address` (`owner`, `admin`, or a
credential's `issuer`) and calls `require_auth()` on it directly.

### `owner` vs. `admin`, and `set_vault_admin` vs. `nominate_admin`

The vault has two roles:

- **`owner`**: the holder who owns the identity/vault. Fixed at
  construction; there is no `transfer_owner` (ownership of the *vault
  contract* is not the same concept as `did-stellar-registry`'s
  `transfer_controller`, which operates on the DID record, a separate
  on-chain object this vault merely links to via `vault_did`).
- **`admin`**: a delegated operational role, defaulting to `owner` at
  construction, that manages day-to-day config (`set_vault_did`,
  `deny_issuer`/`allow_issuer`).

There are two distinct ways to change `admin`:

1. `nominate_admin` / `accept_contract_admin`: the **current admin's own**
   two-step succession handshake (gated by current `admin`, then requires
   the candidate's own auth to accept).
2. `set_vault_admin`: a **one-step override gated by `owner`**, giving the
   owner a direct recovery path if an admin key is lost or compromised,
   without needing the outgoing admin's cooperation.

(The task brief describing this function allows "owner or admin" gating;
Soroban has no way to gate a single call by "signer is A or signer is B"
without an explicit caller parameter in the function signature, which this
one doesn't have. Splitting the two mechanisms by role, as above, was
chosen over picking just one of "owner" or "admin" because it preserves
both capabilities the brief was pointing at -- see
`docs/internal/remaining-work.md`.)

### `vault_did` default

`vault_did()` returns a zero-filled `BytesN<32>` before `set_vault_did` has
ever been called (rather than erroring), since read-only accessors are more
ergonomic for indexers when they always succeed. Treat all-zero as "unset".
No on-chain cross-check against `did-stellar-registry` is performed when
setting it -- callers/indexers should independently verify that the DID's
controller matches this vault's `owner` if that invariant matters to them.

### `revoke_vault`

One-way holder-initiated shutdown: sets a `Revoked` flag that blocks all
further `issue`, `batch_issue`, and `push`. Existing credentials remain
fully readable via `get_vc`/`verify_vc`/`list_vc_ids`. There is no
"un-revoke".

### `revoke` is issuer-gated, not owner-gated

A credential can only be revoked by whoever issued it, protecting issuer
attestation integrity from unilateral owner interference. An owner who wants
to disassociate from a bad issuer entirely should use `deny_issuer` (blocks
*future* issuance) or `revoke_vault` (shuts down the whole vault).

### Issuance fees

`issue`/`batch_issue` call `vc-vault-factory.quote_fee(issuer)`
cross-contract to determine the fee, then charge it via a SEP-41 token
`transfer(issuer, owner, fee)` if the quote is non-zero (skipped entirely
when the quote is `0`, e.g. while the factory has fees disabled). The
payment token is **not** hardcoded -- it's admin-configured via
`set_payment_token`/`payment_token` (an addition beyond the original ABI
sketch), since the "correct" token (e.g. which network's native XLM Stellar
Asset Contract address) varies by deployment target and shouldn't be baked
into the contract. `issue` fails with `PaymentTokenNotSet` if a non-zero fee
is due but no token has been configured. The fee is paid to the vault
**`owner`**: the holder benefits when third parties issue credentials into
their identity vault.

`batch_issue` charges the fee **once per credential** (a batch of N costs N
times the per-credential fee) rather than a flat per-batch fee -- simpler
and more predictable than batch-discount economics.

### `vc_id` generation

```
vc_id = sha256(seq.to_be_bytes() ++ issued_at.to_be_bytes() ++ payload)
```

`seq` is a per-vault monotonic counter (`NextSeq`) that increments on every
new credential, guaranteeing uniqueness within this vault regardless of
payload collisions (two credentials issued with identical payloads still get
distinct ids, since `seq` differs). `receive_push` does not consume a new
`seq` -- see below.

### `push` / `receive_push`

`push` is owner-gated, cross-calls `vc-vault-factory.is_vault(destination)`
to confirm the destination is a real vault (`DestinationNotAVault` if not),
then calls `destination.receive_push(self_address, credential)` and
**hard-deletes** the credential from this vault (not tombstoned with a
`migrated_to` pointer -- chosen to keep storage costs bounded and avoid
adding fields to `VerifiableCredential`; the `push`/`receive_push` events
form an off-chain-indexable migration trail instead).

`receive_push` preserves the credential's original `id`/`issuer`/
`issued_at` (this is a migration of an existing credential, not a new
issuance -- unlike `issue`, it does not run through `guard_issuance` or fee
charging). A repeated call with an id already present in this vault's index
overwrites the stored credential in place rather than appending a duplicate
index entry.

**Caller authentication**: `receive_push` takes an explicit `source_vault`
parameter and calls `source_vault.require_auth()`, then confirms
`vc-vault-factory.is_vault(source_vault)` (`SourceNotAVault` if not).
Soroban has no ambient `msg.sender`, but a contract address's
`require_auth()` only ever succeeds when that exact contract is the one
currently making the call -- there is no signature a third party could
forge for a contract identity -- so this genuinely proves the caller is the
vault it claims to be, closing the previous gap where any address could
call `receive_push` directly and inject an arbitrary credential. This is a
breaking ABI change from earlier `vc-vault` versions (`receive_push` used
to take only `credential`); already-deployed vaults running an older Wasm
are unaffected until upgraded.

### `verify_vc`

Returns a plain `bool` (`false` if not found or revoked, `true` otherwise)
per the original ABI. It does not distinguish "revoked" from "issuer since
denylisted" from "vault revoked" -- see `docs/internal/remaining-work.md`
for a proposed richer status enum as a v0.5 idea.

## Events

Topics are `("vc_vault", "<action>")` for `issue`, `batch_issue`, `revoke`,
`push`, `receive_push`, and `vault_revoked`.

## Errors

| Code | Error | Raised by |
|---|---|---|
| 1 | `NotAdmin` | reserved (see authorization model note) |
| 2 | `NoPendingAdmin` | `accept_contract_admin`, when no admin has been nominated |
| 3 | `IssuerDenied` | `issue`/`batch_issue`, when `issuer` is denylisted |
| 4 | `VcNotFound` | `get_vc`, `revoke`, `push`, when `vc_id` doesn't exist |
| 5 | `VcAlreadyRevoked` | `revoke`, on a credential already revoked |
| 6 | `VaultRevoked` | `issue`/`batch_issue`/`push`, once `revoke_vault` has been called |
| 7 | `NotVaultOwner` | reserved (see authorization model note -- `push`/`set_vault_admin`/`revoke_vault` are gated by `require_auth` directly rather than this code) |
| 8 | `DestinationNotAVault` | `push`, when the destination fails `vc-vault-factory.is_vault` |
| 9 | `PaymentTokenNotSet` | `issue`/`batch_issue`, when a non-zero fee is due but no payment token is configured |
| 10 | `SourceNotAVault` | `receive_push`, when `source_vault` fails `vc-vault-factory.is_vault` |

## Cross-contract dependency on vc-vault-factory

This crate does **not** depend on `vc-vault-factory-contract` as a Cargo
path dependency. A plain crate dependency between two `#[contract]` crates
causes duplicate Wasm export symbols at link time (`#[contractimpl]`
attaches an export name to every public function unconditionally, so both
crates' contract functions end up fighting over the same symbol names in
the dependent's compiled Wasm). Instead, this crate uses
`soroban_sdk::contractimport!` against the factory's **compiled Wasm file**
to generate a lightweight, source-independent client. Practical
consequence: `vc-vault-factory` must be built to Wasm
(`./scripts/build.sh vc-vault-factory`) before `vc-vault` can be built or
tested. `./scripts/build.sh all` builds in the correct order.

## Tests

54 tests in `src/test.rs`: every function's happy path, every error branch
above, the full `issue -> revoke` lifecycle, denylist enforcement, the
`push`/`receive_push` cross-vault flow (using two vault instances registered
in the same test, including dedicated tests that exercise real Soroban
contract self-auth without the suite's usual blanket `mock_all_auths`), and
fee-quote integration against both a lightweight
in-crate mock factory (for push/denylist mechanics) and the **real**,
separately-compiled `vc-vault-factory-contract` Wasm (for genuine end-to-end
`quote_fee`/`is_vault` cross-contract calls). See
`docs/internal/remaining-work.md` for the note on test-count drift from the
root README's original 61-test estimate.
