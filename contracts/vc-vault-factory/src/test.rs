use super::*;
use soroban_sdk::testutils::{Address as _, Events as _};
use soroban_sdk::{IntoVal, Map};

mod vault_wasm {
    soroban_sdk::contractimport!(file = "../../target/wasm32v1-none/release/vc_vault_contract.wasm");
}

fn setup() -> (Env, Address, Address, VcVaultFactoryClient<'static>) {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let wasm_hash = env.deployer().upload_contract_wasm(vault_wasm::WASM);

    let factory_id = env.register(VcVaultFactory, (admin.clone(), wasm_hash));
    let client = VcVaultFactoryClient::new(&env, &factory_id);
    (env, admin, factory_id, client)
}

fn salt(env: &Env, seed: u8) -> BytesN<32> {
    BytesN::from_array(env, &[seed; 32])
}

// ---------- deploy ----------

#[test]
fn deploy_creates_a_vault_marked_in_is_vault() {
    let (env, _admin, _factory_id, client) = setup();
    let owner = Address::generate(&env);

    let vault = client.deploy(&owner, &salt(&env, 1));

    assert!(client.is_vault(&vault));
}

#[test]
fn deploy_is_deterministic_for_same_owner_and_salt() {
    let (env, _admin, factory_id, client) = setup();
    let owner = Address::generate(&env);
    let s = salt(&env, 2);

    let predicted = env
        .deployer()
        .with_address(factory_id.clone(), VcVaultFactory::effective_salt(&env, &owner, &s))
        .deployed_address();
    let deployed = client.deploy(&owner, &s);

    assert_eq!(predicted, deployed);
}

#[test]
fn deploy_new_vault_is_owned_by_owner() {
    let (env, _admin, _factory_id, client) = setup();
    let owner = Address::generate(&env);

    let vault = client.deploy(&owner, &salt(&env, 3));
    let vault_client = vault_wasm::Client::new(&env, &vault);

    assert_eq!(vault_client.vault_owner(), owner);
}

#[test]
#[should_panic(expected = "Error(Contract, #3)")]
fn deploy_fails_on_owner_salt_collision() {
    let (env, _admin, _factory_id, client) = setup();
    let owner = Address::generate(&env);
    let s = salt(&env, 4);

    client.deploy(&owner, &s);
    client.deploy(&owner, &s);
}

#[test]
fn deploy_try_fails_on_owner_salt_collision_returns_error() {
    let (env, _admin, _factory_id, client) = setup();
    let owner = Address::generate(&env);
    let s = salt(&env, 5);

    client.deploy(&owner, &s);
    let result = client.try_deploy(&owner, &s);

    assert!(result.is_err());
}

#[test]
fn deploy_different_owners_with_same_raw_salt_do_not_collide() {
    let (env, _admin, _factory_id, client) = setup();
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);
    let s = salt(&env, 6);

    let vault_alice = client.deploy(&alice, &s);
    let vault_bob = client.deploy(&bob, &s);

    assert_ne!(vault_alice, vault_bob);
    assert!(client.is_vault(&vault_alice));
    assert!(client.is_vault(&vault_bob));
}

#[test]
fn deploy_different_salts_for_same_owner_give_different_vaults() {
    let (env, _admin, _factory_id, client) = setup();
    let owner = Address::generate(&env);

    let vault_a = client.deploy(&owner, &salt(&env, 7));
    let vault_b = client.deploy(&owner, &salt(&env, 8));

    assert_ne!(vault_a, vault_b);
}

#[test]
fn deploy_requires_owner_auth() {
    let (env, _admin, _factory_id, client) = setup();
    let owner = Address::generate(&env);

    client.deploy(&owner, &salt(&env, 9));

    let auths = env.auths();
    assert_eq!(auths[0].0, owner);
}

#[test]
fn deploy_emits_deploy_event() {
    let (env, _admin, _factory_id, client) = setup();
    let owner = Address::generate(&env);

    client.deploy(&owner, &salt(&env, 10));

    assert_eq!(env.events().all().len(), 1);
}

#[test]
fn is_vault_is_false_for_unrelated_address() {
    let (env, _admin, _factory_id, client) = setup();
    let random = Address::generate(&env);
    assert!(!client.is_vault(&random));
}

// ---------- deploy_sponsored ----------

#[test]
fn deploy_sponsored_creates_a_vault_without_owner_auth() {
    let (env, _admin, _factory_id, client) = setup();
    let owner = Address::generate(&env);
    let sponsor = Address::generate(&env);

    let vault = client.deploy_sponsored(&owner, &salt(&env, 11), &sponsor);
    let auths = env.auths();

    assert!(client.is_vault(&vault));
    assert_eq!(auths[0].0, sponsor);
}

#[test]
fn deploy_sponsored_gives_same_address_as_plain_deploy_would() {
    let (env, _admin, factory_id, client) = setup();
    let owner = Address::generate(&env);
    let s = salt(&env, 12);

    let predicted = env
        .deployer()
        .with_address(factory_id, VcVaultFactory::effective_salt(&env, &owner, &s))
        .deployed_address();
    let deployed = client.deploy_sponsored(&owner, &s, &Address::generate(&env));

    assert_eq!(predicted, deployed);
}

#[test]
#[should_panic(expected = "Error(Contract, #3)")]
fn deploy_sponsored_still_respects_collision_rejection() {
    let (env, _admin, _factory_id, client) = setup();
    let owner = Address::generate(&env);
    let s = salt(&env, 13);
    let sponsor = Address::generate(&env);

    client.deploy(&owner, &s);
    client.deploy_sponsored(&owner, &s, &sponsor);
}

// ---------- fees: admin gating ----------

#[test]
fn set_fee_enabled_requires_admin_auth() {
    let (env, admin, _factory_id, client) = setup();
    client.set_fee_enabled(&true);
    assert_eq!(env.auths()[0].0, admin);
}

#[test]
#[should_panic]
fn set_fee_enabled_fails_for_non_admin() {
    let env = Env::default();
    let admin = Address::generate(&env);
    env.mock_all_auths();
    let wasm_hash = env.deployer().upload_contract_wasm(vault_wasm::WASM);
    let factory_id = env.register(VcVaultFactory, (admin, wasm_hash));
    let client = VcVaultFactoryClient::new(&env, &factory_id);

    let impostor = Address::generate(&env);
    client
        .mock_auths(&[soroban_sdk::testutils::MockAuth {
            address: &impostor,
            invoke: &soroban_sdk::testutils::MockAuthInvoke {
                contract: &factory_id,
                fn_name: "set_fee_enabled",
                args: (true,).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .set_fee_enabled(&true);
}

#[test]
fn set_fee_standard_updates_config() {
    let (env, _admin, _factory_id, client) = setup();
    client.set_fee_enabled(&true);
    client.set_fee_standard(&100);

    let issuer = Address::generate(&env);
    assert_eq!(client.quote_fee(&issuer), 100);
}

#[test]
fn set_fee_custom_overrides_standard_for_that_issuer() {
    let (env, _admin, _factory_id, client) = setup();
    let issuer = Address::generate(&env);
    let other = Address::generate(&env);

    client.set_fee_enabled(&true);
    client.set_fee_standard(&100);
    client.set_fee_custom(&issuer, &50);

    assert_eq!(client.quote_fee(&issuer), 50);
    assert_eq!(client.quote_fee(&other), 100);
}

#[test]
fn remove_fee_custom_reverts_to_standard() {
    let (env, _admin, _factory_id, client) = setup();
    let issuer = Address::generate(&env);

    client.set_fee_enabled(&true);
    client.set_fee_standard(&100);
    client.set_fee_custom(&issuer, &50);
    client.remove_fee_custom(&issuer);

    assert_eq!(client.quote_fee(&issuer), 100);
}

#[test]
fn set_min_fee_floors_a_lower_custom_fee() {
    let (env, _admin, _factory_id, client) = setup();
    let issuer = Address::generate(&env);

    client.set_fee_enabled(&true);
    client.set_fee_standard(&100);
    client.set_fee_custom(&issuer, &10);
    client.set_min_fee(&40);

    assert_eq!(client.quote_fee(&issuer), 40);
}

#[test]
fn set_min_fee_floors_the_standard_fee() {
    let (env, _admin, _factory_id, client) = setup();
    let issuer = Address::generate(&env);

    client.set_fee_enabled(&true);
    client.set_fee_standard(&10);
    client.set_min_fee(&40);

    assert_eq!(client.quote_fee(&issuer), 40);
}

#[test]
fn quote_fee_is_zero_when_fees_disabled() {
    let (env, _admin, _factory_id, client) = setup();
    let issuer = Address::generate(&env);

    client.set_fee_standard(&100);
    // fees remain disabled by default (constructor sets enabled: false)
    assert_eq!(client.quote_fee(&issuer), 0);
}

#[test]
fn set_fee_config_replaces_the_whole_config() {
    let (env, _admin, _factory_id, client) = setup();
    let issuer = Address::generate(&env);
    let mut custom_fees = Map::new(&env);
    custom_fees.set(issuer.clone(), 7i128);

    client.set_fee_config(&FeeConfig {
        enabled: true,
        standard_fee: 20,
        min_fee: 0,
        custom_fees,
    });

    assert_eq!(client.quote_fee(&issuer), 7);
}

// ---------- admin nomination ----------

#[test]
fn get_admin_returns_constructor_admin() {
    let (_env, admin, _factory_id, client) = setup();
    assert_eq!(client.get_admin(), admin);
}

#[test]
fn nominate_and_accept_admin_transfers_admin_role() {
    let (env, admin, _factory_id, client) = setup();
    let candidate = Address::generate(&env);

    client.nominate_admin(&candidate);
    client.accept_admin();

    assert_eq!(client.get_admin(), candidate);
    assert_ne!(client.get_admin(), admin);
}

#[test]
fn accept_admin_requires_pending_candidate_auth() {
    let (env, _admin, _factory_id, client) = setup();
    let candidate = Address::generate(&env);

    client.nominate_admin(&candidate);
    client.accept_admin();

    let auths = env.auths();
    assert_eq!(auths[0].0, candidate);
}

#[test]
#[should_panic(expected = "Error(Contract, #2)")]
fn accept_admin_fails_if_none_pending() {
    let (_env, _admin, _factory_id, client) = setup();
    client.accept_admin();
}

#[test]
fn accept_admin_try_fails_if_none_pending_returns_error() {
    let (_env, _admin, _factory_id, client) = setup();
    let result = client.try_accept_admin();
    assert!(result.is_err());
}

#[test]
fn new_admin_can_then_manage_fees() {
    let (env, _admin, _factory_id, client) = setup();
    let candidate = Address::generate(&env);

    client.nominate_admin(&candidate);
    client.accept_admin();
    client.set_fee_enabled(&true);

    let auths = env.auths();
    assert_eq!(auths[0].0, candidate);
}

#[test]
fn nominate_admin_requires_current_admin_auth() {
    let (env, admin, _factory_id, client) = setup();
    let candidate = Address::generate(&env);

    client.nominate_admin(&candidate);

    let auths = env.auths();
    assert_eq!(auths[0].0, admin);
}

#[test]
fn renominating_replaces_pending_candidate() {
    let (env, _admin, _factory_id, client) = setup();
    let first = Address::generate(&env);
    let second = Address::generate(&env);

    client.nominate_admin(&first);
    client.nominate_admin(&second);
    client.accept_admin();

    assert_eq!(client.get_admin(), second);
}
