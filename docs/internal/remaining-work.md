# Remaining work after the core implementation pass

This pass took all three contracts from `todo!()` scaffolding to a
production-shaped implementation with real storage, auth, events, errors,
cross-contract calls, and test coverage. This document lists what was
explicitly deferred, plus every non-obvious design decision made along the
way and why, so a follow-up pass has the full context instead of having to
reverse-engineer intent from the diff.

## Follow-up pass: build reproducibility, a `receive_push` data-integrity fix, and closing the caller-authentication gap

- **`Cargo.lock` is now committed.** It was previously gitignored, which is
  reasonable for a pure library but not for Wasm contracts whose compiled
  hash is recorded in `docs/deployments/*.md` and matched against on-chain
  installs. Concretely, building against freshly-resolved dependencies (as
  of September 2026) fails: `soroban-env-host` 22.1.3's `testutils` pulls in
  `ed25519-dalek`, and a newer `ed25519-dalek` 3.0.0 resolves alongside the
  workspace's other `rand`/`rand_core` 0.6-based dependents, which is
  SemVer-incompatible (`ChaCha20Rng` no longer satisfies the `CryptoRng`
  bound `ed25519-dalek` 3.0.0 expects) and fails to compile. Pinning to
  `ed25519-dalek` 2.2.0 (`cargo update -p ed25519-dalek@3.0.0 --precise
  2.2.0`) resolves it; committing the resulting lockfile makes the fix
  durable instead of a local workaround that silently regresses the next
  time someone runs `cargo build` without a cached lockfile.
- **`vc-vault.receive_push` no longer duplicates index entries on a repeat
  call with the same credential id.** Previously it unconditionally
  `push_back`'d the incoming id into the `VcIds` list; calling it twice with
  the same credential (a retried push, or a duplicate direct call) overwrote
  the stored credential via `put_vc` but appended a second copy of the id to
  the list, so `vc_count()`/`list_vc_ids()` would over-report by one per
  repeat. It now checks `ids.contains(&id)` before appending. See
  `receive_push_called_twice_with_same_id_does_not_duplicate_index_entry` in
  `vc-vault/src/test.rs`.
- **`vc-vault.receive_push`'s caller-authentication gap is closed.** This
  was previously the single highest-priority item flagged for a security
  review (any address could call `receive_push` directly and inject an
  arbitrary credential into any vault). `receive_push` now takes an
  explicit `source_vault: Address` parameter, calls
  `source_vault.require_auth()`, and additionally checks
  `vc-vault-factory.is_vault(source_vault)` (new `SourceNotAVault` error,
  code 10). This works because a *contract* address's `require_auth()` only
  ever succeeds when that exact contract is the one currently making the
  call -- there is no signature a third party could forge for a contract
  identity, unlike an account address which its key-holder could always
  sign for themselves. `push` was updated to pass
  `env.current_contract_address()` as `source_vault`. Verified with two new
  tests that deliberately avoid the suite's usual blanket
  `env.mock_all_auths()` to prove the mechanism holds under real Soroban
  authorization semantics, not just the test harness's default bypass:
  `push_authenticates_source_vault_via_real_contract_self_auth` (the
  legitimate flow succeeds with no auth mocked for the nested call) and
  `receive_push_rejects_spoofed_source_vault_without_auth` (claiming an
  arbitrary vault's address as `source_vault` without being that contract
  fails). `receive_push_fails_if_source_not_a_vault` covers the new error
  branch. **This is a breaking ABI change**: `receive_push` used to take
  only `credential`. No vaults are deployed on mainnet yet (testnet only,
  see below), and the factory's `vault_wasm_hash` only affects future
  `deploy` calls, so existing testnet vault instances keep running the old
  Wasm/ABI until redeployed -- there is still no migration mechanism (see
  "Upgrade/migration tooling" below).

## Explicitly out of scope for this pass

- **Mainnet deployment.** Testnet only; `docs/deployments/mainnet.md`
  remains a placeholder.
- **Formal security review / audit prep.** In particular:
  - Fee-griefing: `quote_fee` is a live cross-contract read at issuance
    time; a malicious factory admin could raise the standard/min fee
    between when an issuer simulates a transaction and when it lands,
    causing an unexpectedly large charge. Worth a rate-limit or
    max-fee-parameter mitigation in a future version.
  - Storage TTL cost modeling: the 30-day threshold / ~1-year bump
    constants (`BUMP_THRESHOLD`/`BUMP_AMOUNT` in each contract) are
    reasonable defaults, not derived from real rent-cost modeling against
    expected write frequency.
- **Upgrade/migration tooling for the vault template.** When a new
  `vc-vault` version ships, already-deployed vaults keep running the old
  Wasm (the factory's `vault_wasm_hash` only affects *future* `deploy`
  calls). There's an admin-settable `set_vault_wasm_hash`-equivalent
  update path via re-running the constructor logic conceptually, but no
  actual migration mechanism (e.g. a per-vault `update_current_contract_wasm`
  admin call, or a factory-driven batch migration) was designed. Open
  question, not attempted.
- **Sponsored-transaction details for `deploy_sponsored`** beyond basic
  auth routing (sponsor authorizes, owner doesn't). Fee-bump transaction
  construction is a client/SDK-layer concern.
- **Rich `verify_vc` status output.** Ships as a plain `bool` per the
  original ABI. A v0.5 idea: an enum distinguishing `Valid` /
  `Revoked` / `IssuerDenylisted` / `VaultRevoked` so relying parties don't
  have to make three separate calls to figure out *why* a credential is
  invalid.
- **Exhaustive fuzz/property testing.** The 122-test suite covers every
  function's happy path and documented error branch; adversarial input
  fuzzing (e.g. malformed `Bytes` payloads, extreme `i128` fee values) is a
  separate pass.

## Test count drift (122 vs. the original 146 estimate)

| Crate | Estimated | Actual |
|---|---|---|
| `did-stellar-registry` | 58 | 38 |
| `vc-vault-factory-contract` | 27 | 30 |
| `vc-vault-contract` | 61 | 54 |

The factory is at parity; registry and vault are lower. The gap is mostly
**consolidation, not missing coverage**: rather than one test per
(function x wrong-signer-address) combination, auth enforcement is checked
via a single `env.auths()` assertion per function (confirming the *correct*
address was the one whose authorization was checked) plus a small number of
dedicated `MockAuth`-based "wrong signer explicitly rejected" tests for the
highest-value paths (registry's `update`/`transfer_controller`/`deactivate`).
Every function's happy path and every documented error code is covered by at
least one test in all three crates; there is no function or error branch
with zero coverage. If exact count parity matters for a follow-up pass, the
fastest way to close the gap is more `MockAuth`-based wrong-signer tests
(one per remaining gated function per crate), which are mechanical to add
but weren't judged to add proportional value here.

## Design decisions worth flagging explicitly

### The "NotAdmin" / "NotVaultOwner" / "NotController" error codes are reserved, not directly reachable

None of the gated functions across all three contracts take a separate
"acting as" caller parameter -- Soroban has no `msg.sender` equivalent, so
the only gating mechanism available is loading the authoritative stored
`Address` (admin/owner/controller) and calling `require_auth()` on it
directly. When an unauthorized party calls a gated function, the **Soroban
host itself** rejects the invocation (a generic authorization failure)
before the contract's own error-returning logic ever runs. These three
error codes are kept in each contract's `errors.rs` for forward
compatibility (e.g. a future version with explicit multi-admin sets or an
added caller parameter) and as defensive fallbacks, but are not exercised by
the "wrong signer" tests -- those instead assert on the host's auth
rejection (`#[should_panic]` with no mocked auth, or `MockAuth` scoped to
the wrong address).

### `set_vault_admin` vs. `nominate_admin`/`accept_contract_admin`

The task brief describes `set_vault_admin` as gated by "owner or current
admin." That OR can't be implemented safely without a caller parameter (see
above -- there's no way to "try owner's auth, fall back to admin's auth" in
a single Soroban invocation; `require_auth()` panics immediately rather than
returning a checkable result). Rather than picking just one role and losing
a capability, the two mechanisms were split: `set_vault_admin` is a
one-step **owner**-gated override (recovery path if an admin key is lost),
and `nominate_admin`/`accept_contract_admin` is the current **admin's** own
two-step succession handshake. Both existing capabilities are preserved;
they're just no longer both reachable through the identical function.

### `deploy_sponsored` lets a sponsor create a vault for an arbitrary owner without that owner's consent

Since only `sponsor` authorizes (not `owner`), any address can sponsor-deploy
a vault "for" any other address. This is intentional (it's the whole point
of a sponsored deployment -- onboarding a holder who hasn't signed anything
yet) but is also a spam vector (an attacker could deploy many vaults
attributed to victim addresses). No rate-limiting or opt-out was
implemented. Worth reconsidering if spam becomes a real problem -- e.g.
requiring the owner to later "claim"/acknowledge a sponsor-deployed vault.

### `receive_push` caller authentication

`vc-vault.receive_push` takes an explicit `source_vault: Address` parameter
and calls `source_vault.require_auth()`, then confirms
`vc-vault-factory.is_vault(source_vault)`. This is the same "explicit
caller parameter + require_auth" pattern noted above as unavailable for the
"owner or admin" OR-gating problem, but it applies cleanly here because
there's only one party being authenticated (not two candidate roles) and
because a *contract* address's `require_auth()` has no forgeable signature
-- it only succeeds when that exact contract is the one currently making
the call. See the "Follow-up pass" section at the top of this document for
the fix, the tests that verify it under real (non-mocked) authorization,
and the resulting breaking ABI change.

### Unbounded `Vec` storage for `DeniedIssuers` and `VcIds`

Both are stored as a single growing `Vec` in persistent storage, rewritten
in full on every push/remove. Fine for the expected scale of a
single-tenant vault (a holder's own credentials, and the issuers they've
personally denylisted) but would not scale to, say, thousands of
credentials in one vault without becoming increasingly expensive per write.
A paginated or indexed structure (e.g. sharding `VcIds` across multiple
storage entries) would be the fix if that scale is ever expected.

### Payment token and fee recipient are new additions beyond the original ABI sketch

The original function list didn't include `set_payment_token`/
`payment_token`. The task brief explicitly asked for a payment-asset
decision ("a reasonable default is native XLM via the SAC -- decide and
document"); hardcoding a network-specific SAC address into the contract was
rejected as fragile (testnet/mainnet native XLM contract IDs differ), so
it's admin-configured instead. The fee is paid to the vault **owner** (not
the factory or a protocol treasury) -- chosen so the holder benefits when
third parties issue credentials into their identity vault, which seemed
like the more defensible default incentive design, but this is a product
decision that could reasonably go the other way.

### Deploy address determinism folds `owner` into the salt

See `contracts/vc-vault-factory/README.md`'s "Deploy determinism" section --
without this, two owners reusing the same raw salt would collide on the
factory's predicted address. Documented there in full; noted here because
it's a correctness-relevant deviation from the literal "use
`with_current_contract(salt)`" instruction in the task brief.
