#![no_std]

//! Single-tenant Verifiable Credential vault. Each holder owns their own
//! instance, deployed by vc-vault-factory. Manages VC storage, issuance
//! status, revocation, and cross-vault migration. Issuance is open (anyone
//! may issue unless denylisted); fees are quoted by the factory at
//! issuance time.
//!
//! See README.md for the full ABI.

use soroban_sdk::{contract, contractimpl, token, Address, Bytes, BytesN, Env, Symbol, Vec};

mod errors;
mod types;

pub use errors::VaultError;
pub use types::{DataKey, VerifiableCredential};

/// Cross-contract binding for vc-vault-factory, generated from its compiled
/// Wasm rather than a Cargo path dependency: a plain crate dependency on
/// another `#[contract]` crate re-exports that crate's contract functions
/// into *this* crate's own Wasm (duplicate `--export` symbols at link time),
/// since `#[contractimpl]` attaches Wasm export names unconditionally. See
/// docs/internal/remaining-work.md for the build-ordering consequence: the
/// factory must be built to Wasm (`./scripts/build.sh vc-vault-factory`)
/// before this crate can be built or tested.
mod factory {
    soroban_sdk::contractimport!(
        file = "../../target/wasm32v1-none/release/vc_vault_factory_contract.wasm"
    );
}
use factory::Client as VcVaultFactoryClient;

/// Baked in at build time; bump on every crate version release.
const VERSION: u32 = 4;

/// Sentinel used for `did` before `set_vault_did` has ever been called.
const UNSET_DID: [u8; 32] = [0u8; 32];

const DAY_IN_LEDGERS: u32 = 17_280;
const BUMP_THRESHOLD: u32 = 30 * DAY_IN_LEDGERS;
const BUMP_AMOUNT: u32 = 365 * DAY_IN_LEDGERS;

fn event_topic(env: &Env, action: &'static str) -> (Symbol, Symbol) {
    (Symbol::new(env, "vc_vault"), Symbol::new(env, action))
}

fn owner(env: &Env) -> Address {
    env.storage().instance().get(&DataKey::Owner).unwrap()
}

fn admin(env: &Env) -> Address {
    env.storage().instance().get(&DataKey::Admin).unwrap()
}

fn factory(env: &Env) -> Address {
    env.storage().instance().get(&DataKey::Factory).unwrap()
}

fn is_revoked(env: &Env) -> bool {
    env.storage()
        .instance()
        .get(&DataKey::Revoked)
        .unwrap_or(false)
}

fn denied_issuers(env: &Env) -> Vec<Address> {
    env.storage()
        .persistent()
        .get(&DataKey::DeniedIssuers)
        .unwrap_or_else(|| Vec::new(env))
}

fn put_denied_issuers(env: &Env, list: &Vec<Address>) {
    env.storage()
        .persistent()
        .set(&DataKey::DeniedIssuers, list);
    env.storage()
        .persistent()
        .extend_ttl(&DataKey::DeniedIssuers, BUMP_THRESHOLD, BUMP_AMOUNT);
}

fn vc_ids(env: &Env) -> Vec<BytesN<32>> {
    env.storage()
        .persistent()
        .get(&DataKey::VcIds)
        .unwrap_or_else(|| Vec::new(env))
}

fn put_vc_ids(env: &Env, list: &Vec<BytesN<32>>) {
    env.storage().persistent().set(&DataKey::VcIds, list);
    env.storage()
        .persistent()
        .extend_ttl(&DataKey::VcIds, BUMP_THRESHOLD, BUMP_AMOUNT);
}

fn put_vc(env: &Env, credential: &VerifiableCredential) {
    let key = DataKey::Vc(credential.id.clone());
    env.storage().persistent().set(&key, credential);
    env.storage()
        .persistent()
        .extend_ttl(&key, BUMP_THRESHOLD, BUMP_AMOUNT);
}

fn get_vc_or_panic(env: &Env, vc_id: &BytesN<32>) -> VerifiableCredential {
    match env.storage().persistent().get(&DataKey::Vc(vc_id.clone())) {
        Some(vc) => vc,
        None => soroban_sdk::panic_with_error!(env, VaultError::VcNotFound),
    }
}

fn next_vc_id(env: &Env, issued_at: u64, payload: &Bytes) -> BytesN<32> {
    let seq: u64 = env.storage().instance().get(&DataKey::NextSeq).unwrap_or(0);
    env.storage().instance().set(&DataKey::NextSeq, &(seq + 1));

    let mut bytes = Bytes::new(env);
    bytes.extend_from_array(&seq.to_be_bytes());
    bytes.extend_from_array(&issued_at.to_be_bytes());
    bytes.append(payload);

    env.crypto().sha256(&bytes).to_bytes()
}

fn charge_fee(env: &Env, issuer: &Address) {
    let fee = VcVaultFactoryClient::new(env, &factory(env)).quote_fee(issuer);
    if fee <= 0 {
        return;
    }
    let token: Address = match env.storage().instance().get(&DataKey::PaymentToken) {
        Some(t) => t,
        None => soroban_sdk::panic_with_error!(env, VaultError::PaymentTokenNotSet),
    };
    token::Client::new(env, &token).transfer(issuer, &owner(env), &fee);
}

fn store_new_credential(
    env: &Env,
    issuer: Address,
    subject: Address,
    payload: Bytes,
) -> BytesN<32> {
    let issued_at = env.ledger().timestamp();
    let id = next_vc_id(env, issued_at, &payload);
    let credential = VerifiableCredential {
        id: id.clone(),
        issuer,
        subject,
        issued_at,
        revoked: false,
        payload,
    };
    put_vc(env, &credential);
    let mut ids = vc_ids(env);
    ids.push_back(id.clone());
    put_vc_ids(env, &ids);
    id
}

#[contract]
pub struct VcVault;

#[contractimpl]
impl VcVault {
    /// Initialize a freshly deployed vault. Called by vc-vault-factory as
    /// the constructor argument to `deploy_v2`. `admin` defaults to
    /// `owner`; use `set_vault_admin` to delegate operational control.
    pub fn __constructor(env: Env, owner: Address, factory: Address) {
        env.storage().instance().set(&DataKey::Owner, &owner);
        env.storage().instance().set(&DataKey::Admin, &owner);
        env.storage().instance().set(&DataKey::Factory, &factory);
        env.storage().instance().set(&DataKey::Revoked, &false);
        env.storage().instance().set(&DataKey::NextSeq, &0u64);
        env.storage()
            .instance()
            .set(&DataKey::Did, &BytesN::<32>::from_array(&env, &UNSET_DID));
        env.storage()
            .instance()
            .extend_ttl(BUMP_THRESHOLD, BUMP_AMOUNT);
    }

    // --- Admin ---

    /// Nominate a successor admin. Gated by the *current admin* (not
    /// necessarily the owner -- see `set_vault_admin` for the owner's
    /// direct-override path).
    pub fn nominate_admin(env: Env, candidate: Address) {
        admin(&env).require_auth();
        env.storage()
            .instance()
            .set(&DataKey::PendingAdmin, &candidate);
    }

    pub fn accept_contract_admin(env: Env) {
        let pending: Address = match env.storage().instance().get(&DataKey::PendingAdmin) {
            Some(p) => p,
            None => soroban_sdk::panic_with_error!(&env, VaultError::NoPendingAdmin),
        };
        pending.require_auth();
        env.storage().instance().set(&DataKey::Admin, &pending);
        env.storage().instance().remove(&DataKey::PendingAdmin);
    }

    /// Read-only: contract version, baked in at build time.
    pub fn version(_env: Env) -> u32 {
        VERSION
    }

    // --- Vault ---

    /// Directly reassign the operational admin. Gated by the *owner*
    /// (distinct from `nominate_admin`/`accept_contract_admin`, which is
    /// the current admin's own two-step succession handshake). This gives
    /// the owner a one-step recovery path if an admin key is lost or
    /// compromised, without needing the outgoing admin's cooperation.
    pub fn set_vault_admin(env: Env, admin: Address) {
        owner(&env).require_auth();
        env.storage().instance().set(&DataKey::Admin, &admin);
    }

    /// Link this vault to a did:stellar identity. Admin-gated. No on-chain
    /// cross-check against did-stellar-registry is performed in this pass
    /// (see docs/internal/remaining-work.md) -- callers/indexers should
    /// independently verify that the DID's controller matches this vault's
    /// owner if that invariant matters to them.
    pub fn set_vault_did(env: Env, did: BytesN<32>) {
        admin(&env).require_auth();
        env.storage().instance().set(&DataKey::Did, &did);
    }

    /// Read-only: the vault's associated did:stellar identity, or a
    /// zero-filled `BytesN<32>` if `set_vault_did` has never been called.
    pub fn vault_did(env: Env) -> BytesN<32> {
        env.storage().instance().get(&DataKey::Did).unwrap()
    }

    /// Read-only: the Stellar account that owns this vault.
    pub fn vault_owner(env: Env) -> Address {
        owner(&env)
    }

    pub fn deny_issuer(env: Env, issuer: Address) {
        admin(&env).require_auth();
        let mut list = denied_issuers(&env);
        if !list.contains(&issuer) {
            list.push_back(issuer);
            put_denied_issuers(&env, &list);
        }
    }

    pub fn allow_issuer(env: Env, issuer: Address) {
        admin(&env).require_auth();
        let mut list = denied_issuers(&env);
        if let Some(idx) = list.first_index_of(&issuer) {
            list.remove(idx);
            put_denied_issuers(&env, &list);
        }
    }

    /// Permanently mark the vault inactive: no further `issue`,
    /// `batch_issue`, or `push` will succeed. Existing credentials remain
    /// readable via `get_vc`/`verify_vc`/`list_vc_ids`. There is no
    /// "un-revoke": this is a one-way holder-initiated shutdown (e.g. the
    /// holder is migrating everything to a new vault via `push` first, or
    /// is decommissioning the identity).
    pub fn revoke_vault(env: Env) {
        owner(&env).require_auth();
        env.storage().instance().set(&DataKey::Revoked, &true);
        env.events().publish(event_topic(&env, "vault_revoked"), ());
    }

    /// Read-only: list of currently denylisted issuers.
    pub fn list_denied_issuers(env: Env) -> Vec<Address> {
        denied_issuers(&env)
    }

    /// Read-only: count of currently denylisted issuers.
    pub fn denied_issuer_count(env: Env) -> u32 {
        denied_issuers(&env).len()
    }

    // --- Credentials ---

    /// Issue a new credential. `issuer` pays the factory-quoted fee (in the
    /// vault's configured payment token) to the vault owner if the fee is
    /// non-zero; `set_payment_token` must have been called by the admin
    /// beforehand in that case.
    pub fn issue(env: Env, issuer: Address, credential: VerifiableCredential) -> BytesN<32> {
        issuer.require_auth();
        Self::guard_issuance(&env, &issuer);
        charge_fee(&env, &issuer);

        let id = store_new_credential(&env, issuer, credential.subject, credential.payload);
        env.events().publish(event_topic(&env, "issue"), id.clone());
        id
    }

    /// Issue several credentials in one call. The denylist/revocation
    /// checks and auth are performed once; the fee is charged once per
    /// credential (a batch of N costs N times the per-credential fee --
    /// simpler and more predictable than a batch discount).
    pub fn batch_issue(
        env: Env,
        issuer: Address,
        credentials: Vec<VerifiableCredential>,
    ) -> Vec<BytesN<32>> {
        issuer.require_auth();
        Self::guard_issuance(&env, &issuer);

        let mut ids = Vec::new(&env);
        for credential in credentials.iter() {
            charge_fee(&env, &issuer);
            let id = store_new_credential(
                &env,
                issuer.clone(),
                credential.subject.clone(),
                credential.payload.clone(),
            );
            ids.push_back(id);
        }
        env.events()
            .publish(event_topic(&env, "batch_issue"), ids.clone());
        ids
    }

    fn guard_issuance(env: &Env, issuer: &Address) {
        if denied_issuers(env).contains(issuer) {
            soroban_sdk::panic_with_error!(env, VaultError::IssuerDenied);
        }
        if is_revoked(env) {
            soroban_sdk::panic_with_error!(env, VaultError::VaultRevoked);
        }
    }

    /// Revoke a credential. Gated by the credential's own issuer (not the
    /// vault owner), so an attestation can only be revoked by whoever made
    /// it -- protecting issuer trust semantics from unilateral owner
    /// interference. Owners who want to disassociate from a bad issuer
    /// entirely should use `deny_issuer` (blocks future issuance) or
    /// `revoke_vault` (shuts down the whole vault).
    pub fn revoke(env: Env, vc_id: BytesN<32>) {
        let mut credential = get_vc_or_panic(&env, &vc_id);
        if credential.revoked {
            soroban_sdk::panic_with_error!(&env, VaultError::VcAlreadyRevoked);
        }
        credential.issuer.require_auth();

        credential.revoked = true;
        put_vc(&env, &credential);
        env.events().publish(event_topic(&env, "revoke"), vc_id);
    }

    /// Push a credential to another vault (cross-vault migration). Only
    /// the vault owner may initiate a push. The credential is hard-deleted
    /// from this vault on success (not tombstoned) to keep storage costs
    /// bounded; the `push`/`receive_push` events form the off-chain
    /// migration trail.
    pub fn push(env: Env, vc_id: BytesN<32>, destination_vault: Address) {
        owner(&env).require_auth();
        if is_revoked(&env) {
            soroban_sdk::panic_with_error!(&env, VaultError::VaultRevoked);
        }
        let credential = get_vc_or_panic(&env, &vc_id);

        let is_vault = VcVaultFactoryClient::new(&env, &factory(&env)).is_vault(&destination_vault);
        if !is_vault {
            soroban_sdk::panic_with_error!(&env, VaultError::DestinationNotAVault);
        }

        VcVaultClient::new(&env, &destination_vault)
            .receive_push(&env.current_contract_address(), &credential);

        env.storage().persistent().remove(&DataKey::Vc(vc_id.clone()));
        let mut ids = vc_ids(&env);
        if let Some(idx) = ids.first_index_of(&vc_id) {
            ids.remove(idx);
            put_vc_ids(&env, &ids);
        }

        env.events().publish(
            event_topic(&env, "push"),
            (vc_id, destination_vault),
        );
    }

    /// Receive a pushed credential from another vault, preserving its
    /// original id/issuer/issued_at (this is a migration of an existing
    /// credential, not a new issuance).
    ///
    /// `source_vault` must be both authenticated and a registered vault:
    /// `require_auth()` on a contract address only ever succeeds when that
    /// exact contract is the one currently making the call (Soroban has no
    /// signature a third party could forge for a contract identity), so this
    /// closes the previous trust-boundary gap where any address could invoke
    /// `receive_push` directly and inject an arbitrary credential -- see
    /// docs/internal/remaining-work.md. A repeated call with the same
    /// credential id (a retried push) overwrites the stored credential in
    /// place rather than appending a second entry to the id index.
    pub fn receive_push(env: Env, source_vault: Address, credential: VerifiableCredential) -> BytesN<32> {
        source_vault.require_auth();
        let is_vault = VcVaultFactoryClient::new(&env, &factory(&env)).is_vault(&source_vault);
        if !is_vault {
            soroban_sdk::panic_with_error!(&env, VaultError::SourceNotAVault);
        }

        let id = credential.id.clone();
        put_vc(&env, &credential);
        let mut ids = vc_ids(&env);
        if !ids.contains(&id) {
            ids.push_back(id.clone());
            put_vc_ids(&env, &ids);
        }

        env.events()
            .publish(event_topic(&env, "receive_push"), id.clone());
        id
    }

    /// Read-only: verify a credential's on-chain status. `false` if not
    /// found or revoked; `true` otherwise. Does not distinguish "revoked"
    /// from "issuer since denylisted" from "vault revoked" -- see
    /// docs/internal/remaining-work.md for a proposed richer v0.5 status.
    pub fn verify_vc(env: Env, vc_id: BytesN<32>) -> bool {
        match env.storage().persistent().get::<_, VerifiableCredential>(&DataKey::Vc(vc_id)) {
            Some(vc) => !vc.revoked,
            None => false,
        }
    }

    /// Read-only: fetch a credential by id.
    pub fn get_vc(env: Env, vc_id: BytesN<32>) -> VerifiableCredential {
        get_vc_or_panic(&env, &vc_id)
    }

    /// Read-only: list all credential ids in this vault.
    pub fn list_vc_ids(env: Env) -> Vec<BytesN<32>> {
        vc_ids(&env)
    }

    /// Read-only: count of credentials in this vault.
    pub fn vc_count(env: Env) -> u32 {
        vc_ids(&env).len()
    }

    // --- Payment configuration (addition beyond the original ABI table;
    // see README.md "Issuance fees" section for rationale) ---

    /// Set the SEP-41 token (e.g. the native XLM Stellar Asset Contract)
    /// used to pay issuance fees quoted by the factory. Admin-gated.
    pub fn set_payment_token(env: Env, token: Address) {
        admin(&env).require_auth();
        env.storage().instance().set(&DataKey::PaymentToken, &token);
    }

    /// Read-only: the currently configured payment token, if any.
    pub fn payment_token(env: Env) -> Address {
        match env.storage().instance().get(&DataKey::PaymentToken) {
            Some(t) => t,
            None => soroban_sdk::panic_with_error!(&env, VaultError::PaymentTokenNotSet),
        }
    }
}

#[cfg(test)]
mod test;
