use soroban_sdk::contracterror;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum VaultFactoryError {
    NotAdmin = 1,
    NoPendingAdmin = 2,
    VaultAlreadyDeployed = 3,
    FeesDisabled = 4,
    BelowMinFee = 5,
}
