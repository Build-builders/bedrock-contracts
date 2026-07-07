use soroban_sdk::contracterror;

/// See README.md for the full error code table.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum DidRegistryError {
    AlreadyExists = 1,
    NotFound = 2,
    NotController = 3,
    AlreadyDeactivated = 4,
    VersionConflict = 5,
}
