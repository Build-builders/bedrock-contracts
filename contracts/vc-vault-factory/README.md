# vc-vault-factory

Deploys and tracks single-tenant `vc-vault` instances, one vault contract per
holder, rather than a shared multi-tenant contract. Derives deterministic
vault addresses from `(owner, salt)`, centralizes fee configuration, and
maintains the `is_vault` registry that vaults use to validate cross-vault
transfers.

## Construction

```rust
__constructor(admin: Address, vault_wasm_hash: BytesN<32>)
```

Bootstraps the factory: sets the initial `admin` and the `vc-vault` template
Wasm hash (installed separately via `stellar contract install`, see
`scripts/deploy.sh`). Fees start **disabled** (`quote_fee` returns `0` for
everyone) until the admin explicitly configures and enables them.

## Storage

- **Instance storage**: `Admin`, `PendingAdmin`, `VaultWasmHash`, `Fees`
  (the `FeeConfig` singleton) -- small, loaded with the contract instance on
  every invocation.
- **Persistent storage**: `Vault(address) -> bool`, one entry per deployed
  vault. Chosen over a `Vec`/owner-indexed map because `is_vault` is called
  by every vault on every cross-vault `push`, so it needs to be a cheap
  single-key point lookup rather than a scan.

## Functions

| Category | Function | Auth |
|---|---|---|
| Deploy | `deploy(owner, salt)` | `owner` |
| Deploy | `deploy_sponsored(owner, salt, sponsor)` | `sponsor` (not `owner` -- see below) |
| Deploy | `is_vault(address)` | none (read-only) |
| Fees | `set_fee_config(config)` | `admin` |
| Fees | `set_fee_enabled(enabled)` | `admin` |
| Fees | `set_fee_standard(amount)` | `admin` |
| Fees | `set_fee_custom(issuer, amount)` | `admin` |
| Fees | `remove_fee_custom(issuer)` | `admin` |
| Fees | `set_min_fee(amount)` | `admin` |
| Fees | `quote_fee(issuer)` | none (read-only) |
| Admin | `nominate_admin(candidate)` | current `admin` |
| Admin | `accept_admin()` | pending candidate |
| Admin | `get_admin()` | none (read-only) |

### Authorization model

Every admin-gated function loads the stored `admin` address and calls
`Address::require_auth()` on it -- there's no `msg.sender` in Soroban, so
this is the only gating mechanism available given none of these functions
take a separate caller parameter. `VaultFactoryError::NotAdmin` is defined
for forward-compatibility/defensive use but is not directly reachable
through these entry points for the same reason described in
`did-stellar-registry`'s README: the host's own auth check rejects an
unauthorized caller before contract logic runs.

### Deploy determinism

`deploy` derives the vault's address from `(this factory's address, salt)`
via `env.deployer().with_current_contract(salt)`. Using the caller-supplied
`salt` *directly* would mean two different owners who happen to reuse the
same raw salt collide on the same predicted address (the second deploy would
spuriously fail as "already deployed" against the first owner's vault). To
prevent that, the factory folds `owner` into the salt first:

```
effective_salt = sha256(owner.to_xdr() ++ salt)
```

This makes the *effective* address a true function of both `owner` and
`salt`: identical `(owner, salt)` always yields the same address (across
calls, and predictable off-chain via the same derivation), and different
owners never collide regardless of salt reuse. Collisions against an
already-deployed vault fail with `VaultAlreadyDeployed`.

### `deploy_sponsored`

Only `sponsor` authorizes this call; `owner` does not need to sign. This is
the point of a sponsored deployment -- e.g. an issuer bootstrapping a vault
for a holder who has not yet funded an account. There is no separate
on-chain deployment fee charged by the factory in this pass; "sponsored"
here only changes *who* authorizes the deployment, not what it costs.
Full fee-bump / sponsored-transaction routing is a client/SDK-layer concern,
out of scope for this contract (see `docs/internal/remaining-work.md`,
which also flags the spam/griefing consideration of letting a sponsor create
a vault "for" an arbitrary owner without that owner's consent).

### `quote_fee` resolution order

1. If `fees.enabled == false`, the quote is `0` (issuance is free).
2. Otherwise: `custom_fees[issuer]` if set, else `standard_fee`.
3. The result from step 2 is floored at `min_fee`, i.e. the effective fee is
   `max(resolved_fee, min_fee)`.

## Events

`deploy` and `deploy_sponsored` (via the shared internal `deploy_vault`)
publish an event with topics `("vc_vault_factory", "deploy")` and
`(owner, vault_address)` as the body.

## Errors

| Code | Error | Raised by |
|---|---|---|
| 1 | `NotAdmin` | reserved; see authorization model note above |
| 2 | `NoPendingAdmin` | `accept_admin`, when no admin has been nominated |
| 3 | `VaultAlreadyDeployed` | `deploy`/`deploy_sponsored`, on `(owner, salt)` collision |
| 4 | `FeesDisabled` | reserved for a future version; `quote_fee` currently returns `0` rather than erroring when fees are disabled (see resolution order above) |
| 5 | `BelowMinFee` | reserved for a future version; `quote_fee` currently floors at `min_fee` rather than erroring |

## Tests

30 tests in `src/test.rs`, including genuine deploy-determinism and
collision-rejection tests against the real Soroban deployer API (using the
compiled `vc-vault-contract` Wasm as a fixture -- see the build-order note in
the root README's Tests section), every fee-config function's admin gating,
the `quote_fee` resolution order, and the full nominate/accept admin
handshake. See `docs/internal/remaining-work.md` for the note on test-count
drift from the root README's original 27-test estimate.
