use super::*;
use soroban_sdk::testutils::{Address as _, Events as _, Ledger as _, MockAuth, MockAuthInvoke};
use soroban_sdk::{vec, IntoVal};

fn setup() -> (Env, DidStellarRegistryClient<'static>) {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(DidStellarRegistry, ());
    let client = DidStellarRegistryClient::new(&env, &contract_id);
    (env, client)
}

fn fragment(env: &Env, seed: u8) -> Bytes {
    Bytes::from_array(env, &[seed; 16])
}

// ---------- register ----------

#[test]
fn register_creates_a_did_record() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 1);

    let record = client.register(&controller, &frag);

    assert_eq!(record.controller, controller);
    assert_eq!(record.version, 0);
    assert!(!record.deactivated);
    assert_eq!(record.created_at, record.updated_at);
}

#[test]
fn register_persists_record_retrievable_via_get() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 2);

    client.register(&controller, &frag);
    let fetched = client.get(&frag);

    assert_eq!(fetched.controller, controller);
    assert_eq!(fetched.version, 0);
}

#[test]
fn register_requires_controller_auth() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 3);

    client.register(&controller, &frag);

    let auths = env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, controller);
}

#[test]
#[should_panic]
fn register_fails_without_any_auth() {
    let env = Env::default();
    let contract_id = env.register(DidStellarRegistry, ());
    let client = DidStellarRegistryClient::new(&env, &contract_id);
    let controller = Address::generate(&env);
    let frag = fragment(&env, 4);

    // No auths mocked at all: require_auth() must fail.
    client.register(&controller, &frag);
}

#[test]
#[should_panic(expected = "Error(Contract, #1)")]
fn register_fails_if_already_exists() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 5);

    client.register(&controller, &frag);
    client.register(&controller, &frag);
}

#[test]
fn register_try_fails_if_already_exists_returns_error() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 6);

    client.register(&controller, &frag);
    let result = client.try_register(&controller, &frag);

    assert!(result.is_err());
}

#[test]
fn register_allows_independent_fragments_for_same_controller() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag_a = fragment(&env, 7);
    let frag_b = fragment(&env, 8);

    client.register(&controller, &frag_a);
    client.register(&controller, &frag_b);

    assert_eq!(client.get(&frag_a).version, 0);
    assert_eq!(client.get(&frag_b).version, 0);
}

#[test]
fn register_emits_register_event() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 9);

    client.register(&controller, &frag);

    let events = env.events().all();
    assert_eq!(events.len(), 1);
}

// ---------- get ----------

#[test]
#[should_panic(expected = "Error(Contract, #2)")]
fn get_fails_if_not_found() {
    let (env, client) = setup();
    let frag = fragment(&env, 10);
    client.get(&frag);
}

#[test]
fn get_try_fails_if_not_found_returns_error() {
    let (env, client) = setup();
    let frag = fragment(&env, 11);
    let result = client.try_get(&frag);
    assert!(result.is_err());
}

#[test]
fn get_reflects_deactivated_flag() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 12);

    client.register(&controller, &frag);
    client.deactivate(&frag);

    assert!(client.get(&frag).deactivated);
}

// ---------- update ----------

#[test]
fn update_bumps_version_and_updated_at() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 13);

    let record = client.register(&controller, &frag);
    env.ledger().with_mut(|li| li.timestamp += 1000);
    let updated = client.update(&frag, &record);

    assert_eq!(updated, ());
    let fetched = client.get(&frag);
    assert_eq!(fetched.version, 1);
    assert!(fetched.updated_at > record.updated_at);
    assert_eq!(fetched.created_at, record.created_at);
}

#[test]
fn update_preserves_controller_from_existing_record() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let other = Address::generate(&env);
    let frag = fragment(&env, 14);

    let mut record = client.register(&controller, &frag);
    record.controller = other;

    client.update(&frag, &record);

    assert_eq!(client.get(&frag).controller, controller);
}

#[test]
fn update_requires_current_controller_auth() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 15);

    let record = client.register(&controller, &frag);
    client.update(&frag, &record);

    let auths = env.auths();
    assert_eq!(auths[0].0, controller);
}

#[test]
#[should_panic]
fn update_fails_if_signed_by_wrong_controller() {
    let env = Env::default();
    let contract_id = env.register(DidStellarRegistry, ());
    let client = DidStellarRegistryClient::new(&env, &contract_id);
    let controller = Address::generate(&env);
    let impostor = Address::generate(&env);
    let frag = fragment(&env, 16);

    env.mock_all_auths();
    let record = client.register(&controller, &frag);

    // Only mock authorization for `impostor`, not the real controller.
    client
        .mock_auths(&[MockAuth {
            address: &impostor,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "update",
                args: (frag.clone(), record.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .update(&frag, &record);
}

#[test]
#[should_panic(expected = "Error(Contract, #2)")]
fn update_fails_if_not_found() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 17);
    let record = DidRecord {
        controller,
        version: 0,
        created_at: 0,
        updated_at: 0,
        deactivated: false,
    };
    client.update(&frag, &record);
}

#[test]
#[should_panic(expected = "Error(Contract, #5)")]
fn update_fails_on_version_conflict() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 18);

    let mut record = client.register(&controller, &frag);
    record.version = 5;
    client.update(&frag, &record);
}

#[test]
fn update_try_fails_on_version_conflict_returns_error() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 19);

    let mut record = client.register(&controller, &frag);
    record.version = 5;
    let result = client.try_update(&frag, &record);

    assert!(result.is_err());
}

#[test]
#[should_panic(expected = "Error(Contract, #4)")]
fn update_fails_if_deactivated() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 20);

    let record = client.register(&controller, &frag);
    client.deactivate(&frag);
    client.update(&frag, &record);
}

#[test]
fn update_can_be_applied_repeatedly_with_fresh_version_each_time() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 21);

    let r0 = client.register(&controller, &frag);
    let r1 = client.get(&frag);
    assert_eq!(r0.version, r1.version);

    client.update(&frag, &r1);
    let r2 = client.get(&frag);
    assert_eq!(r2.version, 1);

    client.update(&frag, &r2);
    let r3 = client.get(&frag);
    assert_eq!(r3.version, 2);
}

// ---------- transfer_controller ----------

#[test]
fn transfer_controller_changes_controller_and_bumps_version() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let new_controller = Address::generate(&env);
    let frag = fragment(&env, 22);

    client.register(&controller, &frag);
    client.transfer_controller(&frag, &new_controller);

    let record = client.get(&frag);
    assert_eq!(record.controller, new_controller);
    assert_eq!(record.version, 1);
}

#[test]
fn transfer_controller_requires_current_controller_auth() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let new_controller = Address::generate(&env);
    let frag = fragment(&env, 23);

    client.register(&controller, &frag);
    client.transfer_controller(&frag, &new_controller);

    let auths = env.auths();
    assert_eq!(auths[0].0, controller);
}

#[test]
#[should_panic]
fn transfer_controller_fails_if_signed_by_wrong_controller() {
    let env = Env::default();
    let contract_id = env.register(DidStellarRegistry, ());
    let client = DidStellarRegistryClient::new(&env, &contract_id);
    let controller = Address::generate(&env);
    let impostor = Address::generate(&env);
    let new_controller = Address::generate(&env);
    let frag = fragment(&env, 24);

    env.mock_all_auths();
    client.register(&controller, &frag);

    client
        .mock_auths(&[MockAuth {
            address: &impostor,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "transfer_controller",
                args: (frag.clone(), new_controller.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .transfer_controller(&frag, &new_controller);
}

#[test]
#[should_panic(expected = "Error(Contract, #2)")]
fn transfer_controller_fails_if_not_found() {
    let (env, client) = setup();
    let new_controller = Address::generate(&env);
    let frag = fragment(&env, 25);
    client.transfer_controller(&frag, &new_controller);
}

#[test]
#[should_panic(expected = "Error(Contract, #4)")]
fn transfer_controller_fails_if_deactivated() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let new_controller = Address::generate(&env);
    let frag = fragment(&env, 26);

    client.register(&controller, &frag);
    client.deactivate(&frag);
    client.transfer_controller(&frag, &new_controller);
}

#[test]
fn transfer_controller_new_controller_can_then_act() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let new_controller = Address::generate(&env);
    let another = Address::generate(&env);
    let frag = fragment(&env, 27);

    client.register(&controller, &frag);
    client.transfer_controller(&frag, &new_controller);
    client.transfer_controller(&frag, &another);

    assert_eq!(client.get(&frag).controller, another);
}

// ---------- deactivate ----------

#[test]
fn deactivate_tombstones_the_record() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 28);

    client.register(&controller, &frag);
    client.deactivate(&frag);

    let record = client.get(&frag);
    assert!(record.deactivated);
    assert_eq!(record.controller, controller);
}

#[test]
fn deactivate_bumps_updated_at_but_not_version() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 29);

    let record = client.register(&controller, &frag);
    env.ledger().with_mut(|li| li.timestamp += 500);
    client.deactivate(&frag);

    let fetched = client.get(&frag);
    assert_eq!(fetched.version, record.version);
    assert!(fetched.updated_at > record.updated_at);
}

#[test]
fn deactivate_requires_controller_auth() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 30);

    client.register(&controller, &frag);
    client.deactivate(&frag);

    let auths = env.auths();
    assert_eq!(auths[0].0, controller);
}

#[test]
#[should_panic]
fn deactivate_fails_if_signed_by_wrong_controller() {
    let env = Env::default();
    let contract_id = env.register(DidStellarRegistry, ());
    let client = DidStellarRegistryClient::new(&env, &contract_id);
    let controller = Address::generate(&env);
    let impostor = Address::generate(&env);
    let frag = fragment(&env, 31);

    env.mock_all_auths();
    client.register(&controller, &frag);

    client
        .mock_auths(&[MockAuth {
            address: &impostor,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "deactivate",
                args: (frag.clone(),).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .deactivate(&frag);
}

#[test]
#[should_panic(expected = "Error(Contract, #2)")]
fn deactivate_fails_if_not_found() {
    let (env, client) = setup();
    let frag = fragment(&env, 32);
    client.deactivate(&frag);
}

#[test]
#[should_panic(expected = "Error(Contract, #4)")]
fn deactivate_fails_if_already_deactivated() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 33);

    client.register(&controller, &frag);
    client.deactivate(&frag);
    client.deactivate(&frag);
}

#[test]
fn deactivate_try_fails_if_already_deactivated_returns_error() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 34);

    client.register(&controller, &frag);
    client.deactivate(&frag);
    let result = client.try_deactivate(&frag);

    assert!(result.is_err());
}

#[test]
fn deactivated_did_still_readable_via_get() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 35);

    client.register(&controller, &frag);
    client.deactivate(&frag);

    let record = client.get(&frag);
    assert_eq!(record.controller, controller);
    assert!(record.deactivated);
}

// ---------- multi-DID / integration ----------

#[test]
fn independent_dids_do_not_interfere() {
    let (env, client) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let frag_alice = fragment(&env, 40);
    let frag_bob = fragment(&env, 41);

    client.register(&alice, &frag_alice);
    client.register(&bob, &frag_bob);
    client.deactivate(&frag_alice);

    assert!(client.get(&frag_alice).deactivated);
    assert!(!client.get(&frag_bob).deactivated);
}

#[test]
fn full_lifecycle_register_update_transfer_deactivate() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let new_controller = Address::generate(&env);
    let frag = fragment(&env, 42);

    let r0 = client.register(&controller, &frag);
    assert_eq!(r0.version, 0);

    client.update(&frag, &r0);
    let r1 = client.get(&frag);
    assert_eq!(r1.version, 1);

    client.transfer_controller(&frag, &new_controller);
    let r2 = client.get(&frag);
    assert_eq!(r2.version, 2);
    assert_eq!(r2.controller, new_controller);

    client.deactivate(&frag);
    let r3 = client.get(&frag);
    assert!(r3.deactivated);
    assert_eq!(r3.version, 2);
}

#[test]
fn register_after_deactivate_on_same_fragment_still_fails() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let frag = fragment(&env, 43);

    client.register(&controller, &frag);
    client.deactivate(&frag);

    let result = client.try_register(&controller, &frag);
    assert!(result.is_err());
}

#[test]
fn vec_of_fragments_can_all_be_registered_and_fetched() {
    let (env, client) = setup();
    let controller = Address::generate(&env);
    let seeds = [50u8, 51, 52, 53, 54];
    let mut frags = vec![&env];
    for s in seeds {
        let f = fragment(&env, s);
        client.register(&controller, &f);
        frags.push_back(f);
    }
    for f in frags.iter() {
        assert_eq!(client.get(&f).controller, controller);
    }
}
