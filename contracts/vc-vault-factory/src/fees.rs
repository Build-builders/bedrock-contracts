use soroban_sdk::{contracttype, Address, Map};

/// Centralized fee configuration read by vaults via `quote_fee` at
/// issuance time.
#[contracttype]
#[derive(Clone)]
pub struct FeeConfig {
    pub enabled: bool,
    pub standard_fee: i128,
    pub min_fee: i128,
    pub custom_fees: Map<Address, i128>,
}
