use soroban_sdk::{contracttype, Address, Bytes, BytesN};

/// On-chain Verifiable Credential record.
#[contracttype]
#[derive(Clone)]
pub struct VerifiableCredential {
    pub id: BytesN<32>,
    pub issuer: Address,
    pub subject: Address,
    pub issued_at: u64,
    pub revoked: bool,
    pub payload: Bytes,
}

/// Storage keys for the vault's instance and persistent data.
///
/// `Owner`, `Admin`, `PendingAdmin`, `Factory`, `Did`, `Revoked`, and
/// `PaymentToken` are small singletons kept in instance storage.
/// `DeniedIssuers` and `VcIds` are unbounded-growth indexes and `Vc(id)` is
/// per-credential data, all kept in persistent storage.
#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    Owner,
    Admin,
    PendingAdmin,
    Factory,
    Did,
    Revoked,
    PaymentToken,
    NextSeq,
    DeniedIssuers,
    VcIds,
    Vc(BytesN<32>),
}
