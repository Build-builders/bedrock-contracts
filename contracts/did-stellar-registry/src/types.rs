use soroban_sdk::{contracttype, Address};

/// On-chain data model for a did:stellar identifier.
/// See docs/did-spec/did-stellar-v0.1.md for the normative definition.
#[contracttype]
#[derive(Clone)]
pub struct DidRecord {
    pub controller: Address,
    pub version: u32,
    pub created_at: u64,
    pub updated_at: u64,
    pub deactivated: bool,
    // TODO: verification methods, services, and other DID Document fields.
}
