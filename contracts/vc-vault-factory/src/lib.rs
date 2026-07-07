#![no_std]

//! Deploys and tracks single-tenant vc-vault instances, one vault contract
//! per holder, rather than a shared multi-tenant contract. Derives
//! deterministic vault addresses from (owner, salt), centralizes fee
//! configuration, and maintains the is_vault registry that vaults use to
//! validate cross-vault transfers.
//!
//! See README.md for the full ABI.

use soroban_sdk::xdr::ToXdr;
use soroban_sdk::{contract, contractimpl, Address, Bytes, BytesN, Env, Map, Symbol};

mod errors;
mod fees;
mod types;

pub use errors::VaultFactoryError;
pub use fees::FeeConfig;
pub use types::DataKey;

/// Approximate number of ledgers per day, assuming a 5 second average
/// ledger close time.
const DAY_IN_LEDGERS: u32 = 17_280;
const BUMP_THRESHOLD: u32 = 30 * DAY_IN_LEDGERS;
const BUMP_AMOUNT: u32 = 365 * DAY_IN_LEDGERS;

fn event_topic(env: &Env, action: &'static str) -> (Symbol, Symbol) {
    (
        Symbol::new(env, "vc_vault_factory"),
        Symbol::new(env, action),
    )
}

fn get_admin(env: &Env) -> Address {
    env.storage()
        .instance()
        .get(&DataKey::Admin)
        .unwrap_optimized_or_panic(env)
}

// Small helper so a missing admin (should be impossible post-construction)
// still fails with a clear panic rather than an opaque unwrap.
trait UnwrapOrAdminPanic<T> {
    fn unwrap_optimized_or_panic(self, env: &Env) -> T;
}

impl<T> UnwrapOrAdminPanic<T> for Option<T> {
    fn unwrap_optimized_or_panic(self, env: &Env) -> T {
        match self {
            Some(v) => v,
            None => soroban_sdk::panic_with_error!(env, VaultFactoryError::NotAdmin),
        }
    }
}

fn get_fees(env: &Env) -> FeeConfig {
    env.storage().instance().get(&DataKey::Fees).unwrap()
}

fn put_fees(env: &Env, fees: &FeeConfig) {
    env.storage().instance().set(&DataKey::Fees, fees);
}

#[contract]
pub struct VcVaultFactory;

#[contractimpl]
impl VcVaultFactory {
    /// Bootstrap the factory: sets the initial admin and the vc-vault
    /// template's Wasm hash (installed separately via
    /// `stellar contract install`, see scripts/deploy.sh). Fees start
    /// disabled; the admin can enable and configure them post-deploy via
    /// `set_fee_config`/`set_fee_enabled`.
    pub fn __constructor(env: Env, admin: Address, vault_wasm_hash: BytesN<32>) {
        env.storage().instance().set(&DataKey::Admin, &admin);
        env.storage()
            .instance()
            .set(&DataKey::VaultWasmHash, &vault_wasm_hash);
        put_fees(
            &env,
            &FeeConfig {
                enabled: false,
                standard_fee: 0,
                min_fee: 0,
                custom_fees: Map::new(&env),
            },
        );
        env.storage()
            .instance()
            .extend_ttl(BUMP_THRESHOLD, BUMP_AMOUNT);
    }

    // --- Deploy ---

    /// Deploy a new single-tenant vault for `owner`, deterministic on `salt`.
    pub fn deploy(env: Env, owner: Address, salt: BytesN<32>) -> Address {
        owner.require_auth();
        Self::deploy_vault(&env, owner, salt)
    }

    /// Deploy a vault with a sponsor covering the deployment fee.
    ///
    /// Only `sponsor` authorizes this call; `owner` does not need to sign,
    /// which is the point of a sponsored deployment (e.g. an issuer
    /// bootstrapping a vault for a holder who has not yet funded an
    /// account). This does intentionally allow a sponsor to create a vault
    /// "for" any owner address without that owner's consent; see
    /// docs/internal/remaining-work.md for the flagged griefing/spam
    /// consideration. There is no separate on-chain deployment fee charged
    /// by the factory in this pass -- "sponsored" here only changes who
    /// authorizes the deployment. Full fee-bump / sponsored-transaction fee
    /// routing is a client/SDK-layer concern, out of scope for this
    /// contract (see remaining-work.md).
    pub fn deploy_sponsored(env: Env, owner: Address, salt: BytesN<32>, sponsor: Address) -> Address {
        sponsor.require_auth();
        Self::deploy_vault(&env, owner, salt)
    }

    /// Fold `owner` into the caller-supplied `salt` before handing it to
    /// the deployer. The SDK's `with_current_contract(salt)` derives the
    /// deployed address from *only* (this factory's address, salt); if we
    /// used the raw salt directly, two different owners reusing the same
    /// salt value would collide on the same predicted address (the second
    /// deploy would spuriously fail as "already deployed" against the
    /// first owner's vault). Hashing `(owner, salt)` together makes the
    /// effective salt -- and therefore the deployed address -- a true
    /// function of both inputs, matching the documented determinism
    /// contract: same `(owner, salt)` always yields the same address, and
    /// different owners never collide regardless of salt reuse.
    fn effective_salt(env: &Env, owner: &Address, salt: &BytesN<32>) -> BytesN<32> {
        let mut bytes: Bytes = owner.clone().to_xdr(env);
        bytes.append(&Bytes::from(salt.clone()));
        env.crypto().sha256(&bytes).to_bytes()
    }

    fn deploy_vault(env: &Env, owner: Address, salt: BytesN<32>) -> Address {
        let deployer = env
            .deployer()
            .with_current_contract(Self::effective_salt(env, &owner, &salt));
        let vault_address = deployer.deployed_address();

        let key = DataKey::Vault(vault_address.clone());
        if env.storage().persistent().has(&key) {
            soroban_sdk::panic_with_error!(env, VaultFactoryError::VaultAlreadyDeployed);
        }

        let wasm_hash: BytesN<32> = env.storage().instance().get(&DataKey::VaultWasmHash).unwrap();
        let deployed = deployer.deploy_v2(wasm_hash, (owner.clone(), env.current_contract_address()));

        env.storage().persistent().set(&key, &true);
        env.storage()
            .persistent()
            .extend_ttl(&key, BUMP_THRESHOLD, BUMP_AMOUNT);

        env.events()
            .publish(event_topic(env, "deploy"), (owner, deployed.clone()));

        deployed
    }

    /// Read-only: whether `address` is a vault deployed by this factory.
    pub fn is_vault(env: Env, address: Address) -> bool {
        env.storage()
            .persistent()
            .get(&DataKey::Vault(address))
            .unwrap_or(false)
    }

    // --- Fees ---

    pub fn set_fee_config(env: Env, config: FeeConfig) {
        get_admin(&env).require_auth();
        put_fees(&env, &config);
    }

    pub fn set_fee_enabled(env: Env, enabled: bool) {
        get_admin(&env).require_auth();
        let mut fees = get_fees(&env);
        fees.enabled = enabled;
        put_fees(&env, &fees);
    }

    pub fn set_fee_standard(env: Env, amount: i128) {
        get_admin(&env).require_auth();
        let mut fees = get_fees(&env);
        fees.standard_fee = amount;
        put_fees(&env, &fees);
    }

    pub fn set_fee_custom(env: Env, issuer: Address, amount: i128) {
        get_admin(&env).require_auth();
        let mut fees = get_fees(&env);
        fees.custom_fees.set(issuer, amount);
        put_fees(&env, &fees);
    }

    pub fn remove_fee_custom(env: Env, issuer: Address) {
        get_admin(&env).require_auth();
        let mut fees = get_fees(&env);
        fees.custom_fees.remove(issuer);
        put_fees(&env, &fees);
    }

    pub fn set_min_fee(env: Env, amount: i128) {
        get_admin(&env).require_auth();
        let mut fees = get_fees(&env);
        fees.min_fee = amount;
        put_fees(&env, &fees);
    }

    /// Read-only: quote the issuance fee for `issuer`.
    ///
    /// Resolution order: if fees are disabled, the quote is `0` (issuance
    /// is free). Otherwise: `custom_fees[issuer]` if set, else
    /// `standard_fee`, floored at `min_fee` (i.e. the effective fee is
    /// `max(resolved_fee, min_fee)`).
    pub fn quote_fee(env: Env, issuer: Address) -> i128 {
        let fees = get_fees(&env);
        if !fees.enabled {
            return 0;
        }
        let resolved = fees.custom_fees.get(issuer).unwrap_or(fees.standard_fee);
        if resolved < fees.min_fee {
            fees.min_fee
        } else {
            resolved
        }
    }

    // --- Admin ---

    pub fn nominate_admin(env: Env, candidate: Address) {
        get_admin(&env).require_auth();
        env.storage()
            .instance()
            .set(&DataKey::PendingAdmin, &candidate);
    }

    pub fn accept_admin(env: Env) {
        let pending: Address = match env.storage().instance().get(&DataKey::PendingAdmin) {
            Some(p) => p,
            None => soroban_sdk::panic_with_error!(&env, VaultFactoryError::NoPendingAdmin),
        };
        pending.require_auth();

        env.storage().instance().set(&DataKey::Admin, &pending);
        env.storage().instance().remove(&DataKey::PendingAdmin);
    }

    /// Read-only: current admin address.
    pub fn get_admin(env: Env) -> Address {
        get_admin(&env)
    }
}

#[cfg(test)]
mod test;
