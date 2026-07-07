#![no_std]

//! On-chain registry for the did:stellar decentralized identifier method (v0.1).
//! Stores the authoritative DidRecord for each DID on Stellar, readable
//! directly from RPC without an indexer.
//!
//! See README.md for the full ABI, authorization model, and error codes, and
//! docs/did-spec/did-stellar-v0.1.md at the repo root for the method spec.

use soroban_sdk::{contract, contractimpl, Address, Bytes, Env, Symbol};

mod errors;
mod types;

pub use errors::DidRegistryError;
pub use types::DidRecord;

/// Approximate number of ledgers per day, assuming a 5 second average
/// ledger close time. Used to size TTL bumps in ledger units.
const DAY_IN_LEDGERS: u32 = 17_280;

/// Extend a record's TTL once it drops within 30 days of expiring.
const BUMP_THRESHOLD: u32 = 30 * DAY_IN_LEDGERS;

/// ... out to roughly 1 year from the point of the bump.
const BUMP_AMOUNT: u32 = 365 * DAY_IN_LEDGERS;

fn event_topic(env: &Env, action: &'static str) -> (Symbol, Symbol) {
    (Symbol::new(env, "did_registry"), Symbol::new(env, action))
}

fn load(env: &Env, fragment: &Bytes) -> DidRecord {
    match env.storage().persistent().get(fragment) {
        Some(record) => record,
        None => panic_with_not_found(env),
    }
}

fn panic_with_not_found(env: &Env) -> ! {
    soroban_sdk::panic_with_error!(env, DidRegistryError::NotFound)
}

fn store(env: &Env, fragment: &Bytes, record: &DidRecord) {
    env.storage().persistent().set(fragment, record);
    env.storage()
        .persistent()
        .extend_ttl(fragment, BUMP_THRESHOLD, BUMP_AMOUNT);
}

#[contract]
pub struct DidStellarRegistry;

#[contractimpl]
impl DidStellarRegistry {
    /// Create a new DID. Fails if a record already exists at this fragment.
    pub fn register(env: Env, controller: Address, fragment: Bytes) -> DidRecord {
        controller.require_auth();

        if env.storage().persistent().has(&fragment) {
            soroban_sdk::panic_with_error!(&env, DidRegistryError::AlreadyExists);
        }

        let now = env.ledger().timestamp();
        let record = DidRecord {
            controller,
            version: 0,
            created_at: now,
            updated_at: now,
            deactivated: false,
        };

        store(&env, &fragment, &record);
        env.events()
            .publish(event_topic(&env, "register"), fragment);

        record
    }

    /// Replace the full DID record (optimistic concurrency via version bump).
    ///
    /// `record.version` must match the currently stored version exactly, or
    /// the call fails with `VersionConflict`. `controller`, `created_at`, and
    /// `deactivated` are not taken from the input: they are preserved from
    /// the stored record so that this generic path cannot be used to bypass
    /// the dedicated `transfer_controller` / `deactivate` operations. For
    /// v0.1 there are no other mutable DID Document fields, so `update`
    /// currently only advances `version`/`updated_at`; it exists to give
    /// future fields (verification methods, services) a concurrency-safe
    /// write path without a contract upgrade.
    pub fn update(env: Env, fragment: Bytes, record: DidRecord) {
        let existing = load(&env, &fragment);
        existing.controller.require_auth();

        if existing.deactivated {
            soroban_sdk::panic_with_error!(&env, DidRegistryError::AlreadyDeactivated);
        }
        if record.version != existing.version {
            soroban_sdk::panic_with_error!(&env, DidRegistryError::VersionConflict);
        }

        let updated = DidRecord {
            controller: existing.controller,
            version: existing.version + 1,
            created_at: existing.created_at,
            updated_at: env.ledger().timestamp(),
            deactivated: existing.deactivated,
        };

        store(&env, &fragment, &updated);
        env.events().publish(event_topic(&env, "update"), fragment);
    }

    /// Transfer control of a DID to a different Stellar account.
    pub fn transfer_controller(env: Env, fragment: Bytes, new_controller: Address) {
        let existing = load(&env, &fragment);

        if existing.deactivated {
            soroban_sdk::panic_with_error!(&env, DidRegistryError::AlreadyDeactivated);
        }
        existing.controller.require_auth();

        let updated = DidRecord {
            controller: new_controller,
            version: existing.version + 1,
            created_at: existing.created_at,
            updated_at: env.ledger().timestamp(),
            deactivated: existing.deactivated,
        };

        store(&env, &fragment, &updated);
        env.events()
            .publish(event_topic(&env, "transfer_controller"), fragment);
    }

    /// Permanently deactivate a DID (tombstone).
    pub fn deactivate(env: Env, fragment: Bytes) {
        let existing = load(&env, &fragment);

        if existing.deactivated {
            soroban_sdk::panic_with_error!(&env, DidRegistryError::AlreadyDeactivated);
        }
        existing.controller.require_auth();

        let updated = DidRecord {
            controller: existing.controller,
            version: existing.version,
            created_at: existing.created_at,
            updated_at: env.ledger().timestamp(),
            deactivated: true,
        };

        store(&env, &fragment, &updated);
        env.events()
            .publish(event_topic(&env, "deactivate"), fragment);
    }

    /// Read-only: return the current DidRecord.
    pub fn get(env: Env, fragment: Bytes) -> DidRecord {
        load(&env, &fragment)
    }
}

#[cfg(test)]
mod test;
