use soroban_sdk::{contracttype, Address};

/// Registry entry tracked per deployed vault.
#[contracttype]
#[derive(Clone)]
pub struct VaultEntry {
    pub owner: Address,
    pub vault_address: Address,
    pub deployed_at: u64,
}

/// Storage keys for the factory's instance and persistent data.
///
/// `Admin`, `PendingAdmin`, `VaultWasmHash`, and `Fees` are small singletons
/// kept in instance storage (loaded with the contract instance on every
/// invocation). `Vault(address)` is a per-deployed-vault marker kept in
/// persistent storage since the set can grow unbounded and is only looked up
/// for the specific address in question (cheap point reads from `is_vault`,
/// called by every vault on cross-vault transfers).
#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    Admin,
    PendingAdmin,
    VaultWasmHash,
    Fees,
    Vault(Address),
}
