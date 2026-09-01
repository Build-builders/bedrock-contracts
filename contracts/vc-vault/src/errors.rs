use soroban_sdk::contracterror;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum VaultError {
    NotAdmin = 1,
    NoPendingAdmin = 2,
    IssuerDenied = 3,
    VcNotFound = 4,
    VcAlreadyRevoked = 5,
    VaultRevoked = 6,
    NotVaultOwner = 7,
    DestinationNotAVault = 8,
    PaymentTokenNotSet = 9,
    SourceNotAVault = 10,
}
