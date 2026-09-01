use super::*;
use soroban_sdk::testutils::{Address as _, MockAuth, MockAuthInvoke};
use soroban_sdk::{token, vec, IntoVal};

/// A minimal stand-in for vc-vault-factory, used for tests that only care
/// about the *shape* of the cross-contract call (push/receive_push
/// mechanics, denylist/revocation gating) rather than the factory's real
/// fee-resolution logic. Registered natively (no Wasm needed) since it
/// lives in this same crate's test binary; `VcVaultFactoryClient` dispatches
/// to it by function name exactly as it would to the real factory.
mod mock_factory {
    use soroban_sdk::{contract, contractimpl, Address, Env};

    #[contract]
    pub struct MockFactory;

    #[contractimpl]
    impl MockFactory {
        pub fn __constructor(env: Env, is_vault_result: bool, fee: i128) {
            env.storage().instance().set(&0u32, &is_vault_result);
            env.storage().instance().set(&1u32, &fee);
        }

        pub fn is_vault(env: Env, _address: Address) -> bool {
            env.storage().instance().get(&0u32).unwrap_or(false)
        }

        pub fn quote_fee(env: Env, _issuer: Address) -> i128 {
            env.storage().instance().get(&1u32).unwrap_or(0)
        }
    }
}

fn mock_factory(env: &Env, is_vault_result: bool, fee: i128) -> Address {
    env.register(mock_factory::MockFactory, (is_vault_result, fee))
}

fn setup() -> (Env, Address, Address, VcVaultClient<'static>) {
    let env = Env::default();
    env.mock_all_auths();

    let owner = Address::generate(&env);
    let factory = mock_factory(&env, true, 0);
    let vault_id = env.register(VcVault, (owner.clone(), factory.clone()));
    let client = VcVaultClient::new(&env, &vault_id);
    (env, owner, factory, client)
}

fn credential(env: &Env, subject: &Address, payload: &[u8]) -> VerifiableCredential {
    VerifiableCredential {
        id: BytesN::from_array(env, &[0u8; 32]),
        issuer: subject.clone(),
        subject: subject.clone(),
        issued_at: 0,
        revoked: false,
        payload: Bytes::from_slice(env, payload),
    }
}

// ---------- admin ----------

#[test]
fn version_returns_constant() {
    let (_env, _owner, _factory, client) = setup();
    assert_eq!(client.version(), VERSION);
}

#[test]
fn nominate_and_accept_contract_admin_transfers_admin() {
    let (env, _owner, _factory, client) = setup();
    let candidate = Address::generate(&env);

    client.nominate_admin(&candidate);
    client.accept_contract_admin();

    // The new admin can now perform admin-gated actions.
    client.deny_issuer(&Address::generate(&env));
    assert_eq!(env.auths()[0].0, candidate);
}

#[test]
fn accept_contract_admin_requires_pending_candidate_auth() {
    let (env, _owner, _factory, client) = setup();
    let candidate = Address::generate(&env);

    client.nominate_admin(&candidate);
    client.accept_contract_admin();

    assert_eq!(env.auths()[0].0, candidate);
}

#[test]
#[should_panic(expected = "Error(Contract, #2)")]
fn accept_contract_admin_fails_if_none_pending() {
    let (_env, _owner, _factory, client) = setup();
    client.accept_contract_admin();
}

#[test]
fn accept_contract_admin_try_fails_if_none_pending_returns_error() {
    let (_env, _owner, _factory, client) = setup();
    assert!(client.try_accept_contract_admin().is_err());
}

#[test]
fn nominate_admin_requires_current_admin_auth() {
    let (env, owner, _factory, client) = setup();
    let candidate = Address::generate(&env);

    client.nominate_admin(&candidate);

    // Admin defaults to owner at construction.
    assert_eq!(env.auths()[0].0, owner);
}

// ---------- vault config ----------

#[test]
fn vault_owner_returns_constructor_owner() {
    let (_env, owner, _factory, client) = setup();
    assert_eq!(client.vault_owner(), owner);
}

#[test]
fn set_vault_admin_requires_owner_auth() {
    let (env, owner, _factory, client) = setup();
    let new_admin = Address::generate(&env);

    client.set_vault_admin(&new_admin);

    assert_eq!(env.auths()[0].0, owner);
}

#[test]
fn set_vault_admin_lets_new_admin_manage_vault() {
    let (env, _owner, _factory, client) = setup();
    let new_admin = Address::generate(&env);

    client.set_vault_admin(&new_admin);
    client.deny_issuer(&Address::generate(&env));

    assert_eq!(env.auths()[0].0, new_admin);
}

#[test]
fn vault_did_defaults_to_zero_sentinel() {
    let (env, _owner, _factory, client) = setup();
    assert_eq!(client.vault_did(), BytesN::<32>::from_array(&env, &[0u8; 32]));
}

#[test]
fn set_vault_did_updates_vault_did() {
    let (env, _owner, _factory, client) = setup();
    let did = BytesN::from_array(&env, &[7u8; 32]);

    client.set_vault_did(&did);

    assert_eq!(client.vault_did(), did);
}

#[test]
fn set_vault_did_requires_admin_auth() {
    let (env, owner, _factory, client) = setup();
    let did = BytesN::from_array(&env, &[7u8; 32]);

    client.set_vault_did(&did);

    assert_eq!(env.auths()[0].0, owner);
}

#[test]
fn deny_issuer_adds_to_denylist() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);

    client.deny_issuer(&issuer);

    assert_eq!(client.list_denied_issuers(), vec![&env, issuer]);
}

#[test]
fn deny_issuer_is_idempotent() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);

    client.deny_issuer(&issuer);
    client.deny_issuer(&issuer);

    assert_eq!(client.denied_issuer_count(), 1);
}

#[test]
fn allow_issuer_removes_from_denylist() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);

    client.deny_issuer(&issuer);
    client.allow_issuer(&issuer);

    assert_eq!(client.denied_issuer_count(), 0);
}

#[test]
fn deny_issuer_requires_admin_auth() {
    let (env, owner, _factory, client) = setup();
    let issuer = Address::generate(&env);

    client.deny_issuer(&issuer);

    assert_eq!(env.auths()[0].0, owner);
}

#[test]
fn list_denied_issuers_and_count_stay_in_sync() {
    let (env, _owner, _factory, client) = setup();
    let a = Address::generate(&env);
    let b = Address::generate(&env);

    client.deny_issuer(&a);
    client.deny_issuer(&b);

    assert_eq!(client.denied_issuer_count(), 2);
    assert_eq!(client.list_denied_issuers().len(), 2);
}

#[test]
fn revoke_vault_requires_owner_auth() {
    let (env, owner, _factory, client) = setup();
    client.revoke_vault();
    assert_eq!(env.auths()[0].0, owner);
}

#[test]
#[should_panic(expected = "Error(Contract, #6)")]
fn revoke_vault_blocks_further_issuance() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);
    client.revoke_vault();
    client.issue(&issuer, &credential(&env, &issuer, b"payload"));
}

#[test]
fn revoke_vault_does_not_block_reads_of_existing_credentials() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);
    let id = client.issue(&issuer, &credential(&env, &issuer, b"payload"));

    client.revoke_vault();

    assert!(client.verify_vc(&id));
    assert_eq!(client.get_vc(&id).id, id);
}

#[test]
#[should_panic(expected = "Error(Contract, #6)")]
fn revoke_vault_blocks_push() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);
    let id = client.issue(&issuer, &credential(&env, &issuer, b"payload"));

    client.revoke_vault();
    client.push(&id, &Address::generate(&env));
}

// ---------- issue ----------

#[test]
fn issue_creates_a_credential_readable_via_get_vc() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);
    let subject = Address::generate(&env);

    let id = client.issue(&issuer, &credential(&env, &subject, b"hello"));
    let vc = client.get_vc(&id);

    assert_eq!(vc.issuer, issuer);
    assert_eq!(vc.subject, subject);
    assert!(!vc.revoked);
    assert_eq!(vc.payload, Bytes::from_slice(&env, b"hello"));
}

#[test]
fn issue_requires_issuer_auth() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);

    client.issue(&issuer, &credential(&env, &issuer, b"payload"));

    assert_eq!(env.auths()[0].0, issuer);
}

#[test]
#[should_panic(expected = "Error(Contract, #3)")]
fn issue_fails_for_denied_issuer() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);
    client.deny_issuer(&issuer);
    client.issue(&issuer, &credential(&env, &issuer, b"payload"));
}

#[test]
fn issue_adds_id_to_list_vc_ids_and_increments_count() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);

    let id = client.issue(&issuer, &credential(&env, &issuer, b"a"));

    assert_eq!(client.vc_count(), 1);
    assert_eq!(client.list_vc_ids(), vec![&env, id]);
}

#[test]
fn issue_generates_unique_ids_for_identical_payloads() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);

    let id1 = client.issue(&issuer, &credential(&env, &issuer, b"same"));
    let id2 = client.issue(&issuer, &credential(&env, &issuer, b"same"));

    assert_ne!(id1, id2);
    assert_eq!(client.vc_count(), 2);
}

#[test]
fn issue_free_when_fees_disabled_on_factory() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);
    // mock factory quotes fee = 0; no payment_token configured at all.
    client.issue(&issuer, &credential(&env, &issuer, b"free"));
    assert_eq!(client.vc_count(), 1);
}

#[test]
#[should_panic(expected = "Error(Contract, #9)")]
fn issue_fails_if_fee_due_but_payment_token_not_set() {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let factory = mock_factory(&env, true, 50);
    let vault_id = env.register(VcVault, (owner, factory));
    let client = VcVaultClient::new(&env, &vault_id);
    let issuer = Address::generate(&env);

    client.issue(&issuer, &credential(&env, &issuer, b"payload"));
}

#[test]
fn issue_charges_fee_from_issuer_to_owner() {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let factory = mock_factory(&env, true, 50);
    let vault_id = env.register(VcVault, (owner.clone(), factory));
    let client = VcVaultClient::new(&env, &vault_id);

    let token_admin = Address::generate(&env);
    let token = env.register_stellar_asset_contract_v2(token_admin.clone());
    let token_address = token.address();
    token::StellarAssetClient::new(&env, &token_address).mint(&Address::generate(&env), &0);

    client.set_payment_token(&token_address);

    let issuer = Address::generate(&env);
    token::StellarAssetClient::new(&env, &token_address).mint(&issuer, &1000);

    client.issue(&issuer, &credential(&env, &issuer, b"payload"));

    let token_client = token::Client::new(&env, &token_address);
    assert_eq!(token_client.balance(&issuer), 950);
    assert_eq!(token_client.balance(&owner), 50);
}

// ---------- batch_issue ----------

#[test]
fn batch_issue_creates_all_credentials() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);
    let creds = vec![
        &env,
        credential(&env, &issuer, b"a"),
        credential(&env, &issuer, b"b"),
        credential(&env, &issuer, b"c"),
    ];

    let ids = client.batch_issue(&issuer, &creds);

    assert_eq!(ids.len(), 3);
    assert_eq!(client.vc_count(), 3);
}

#[test]
fn batch_issue_requires_issuer_auth() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);
    let creds = vec![&env, credential(&env, &issuer, b"a")];

    client.batch_issue(&issuer, &creds);

    assert_eq!(env.auths()[0].0, issuer);
}

#[test]
#[should_panic(expected = "Error(Contract, #3)")]
fn batch_issue_fails_for_denied_issuer() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);
    client.deny_issuer(&issuer);
    let creds = vec![&env, credential(&env, &issuer, b"a")];
    client.batch_issue(&issuer, &creds);
}

#[test]
fn batch_issue_charges_fee_per_credential() {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let factory = mock_factory(&env, true, 10);
    let vault_id = env.register(VcVault, (owner.clone(), factory));
    let client = VcVaultClient::new(&env, &vault_id);

    let token_admin = Address::generate(&env);
    let token = env.register_stellar_asset_contract_v2(token_admin);
    let token_address = token.address();
    client.set_payment_token(&token_address);

    let issuer = Address::generate(&env);
    token::StellarAssetClient::new(&env, &token_address).mint(&issuer, &1000);

    let creds = vec![
        &env,
        credential(&env, &issuer, b"a"),
        credential(&env, &issuer, b"b"),
    ];
    client.batch_issue(&issuer, &creds);

    let token_client = token::Client::new(&env, &token_address);
    assert_eq!(token_client.balance(&owner), 20);
    assert_eq!(token_client.balance(&issuer), 980);
}

// ---------- revoke ----------

#[test]
fn revoke_marks_credential_revoked() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);
    let id = client.issue(&issuer, &credential(&env, &issuer, b"a"));

    client.revoke(&id);

    assert!(client.get_vc(&id).revoked);
    assert!(!client.verify_vc(&id));
}

#[test]
fn revoke_requires_issuer_auth_not_owner() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);
    let id = client.issue(&issuer, &credential(&env, &issuer, b"a"));

    client.revoke(&id);

    assert_eq!(env.auths()[0].0, issuer);
}

#[test]
#[should_panic(expected = "Error(Contract, #4)")]
fn revoke_fails_if_not_found() {
    let (env, _owner, _factory, client) = setup();
    client.revoke(&BytesN::from_array(&env, &[9u8; 32]));
}

#[test]
#[should_panic(expected = "Error(Contract, #5)")]
fn revoke_fails_if_already_revoked() {
    let (env, _owner, _factory, client) = setup();
    let issuer = Address::generate(&env);
    let id = client.issue(&issuer, &credential(&env, &issuer, b"a"));

    client.revoke(&id);
    client.revoke(&id);
}

// ---------- push / receive_push ----------

#[test]
fn push_moves_credential_to_destination_vault() {
    let (env, owner, factory, client) = setup();
    let other_owner = Address::generate(&env);
    let destination_id = env.register(VcVault, (other_owner, factory));
    let destination = VcVaultClient::new(&env, &destination_id);

    let issuer = Address::generate(&env);
    let id = client.issue(&issuer, &credential(&env, &issuer, b"a"));

    client.push(&id, &destination_id);

    assert_eq!(client.vc_count(), 0);
    assert_eq!(destination.vc_count(), 1);
    assert_eq!(destination.get_vc(&id).issuer, issuer);
    let _ = owner;
}

#[test]
fn push_requires_owner_auth() {
    let (env, owner, factory, client) = setup();
    let destination_id = env.register(VcVault, (Address::generate(&env), factory));
    let issuer = Address::generate(&env);
    let id = client.issue(&issuer, &credential(&env, &issuer, b"a"));

    client.push(&id, &destination_id);

    assert_eq!(env.auths()[0].0, owner);
}

#[test]
#[should_panic(expected = "Error(Contract, #4)")]
fn push_fails_if_vc_not_found() {
    let (env, _owner, factory, client) = setup();
    let destination_id = env.register(VcVault, (Address::generate(&env), factory));
    client.push(&BytesN::from_array(&env, &[3u8; 32]), &destination_id);
}

#[test]
#[should_panic(expected = "Error(Contract, #8)")]
fn push_fails_if_destination_not_a_vault() {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let factory = mock_factory(&env, false, 0);
    let vault_id = env.register(VcVault, (owner, factory));
    let client = VcVaultClient::new(&env, &vault_id);

    let issuer = Address::generate(&env);
    let id = client.issue(&issuer, &credential(&env, &issuer, b"a"));

    client.push(&id, &Address::generate(&env));
}

#[test]
fn push_against_real_factory_fails_for_unregistered_destination() {
    // Genuine cross-contract call into the real, compiled
    // vc-vault-factory-contract Wasm (not the lightweight mock), proving
    // the is_vault integration works end-to-end: nothing was deployed
    // through this factory, so any address is correctly reported as not
    // a vault.
    let env = Env::default();
    env.mock_all_auths();

    let factory_admin = Address::generate(&env);
    let dummy_hash = BytesN::from_array(&env, &[0u8; 32]);
    let factory_id = env.register(super::factory::WASM, (factory_admin, dummy_hash));

    let owner = Address::generate(&env);
    let vault_id = env.register(VcVault, (owner, factory_id));
    let client = VcVaultClient::new(&env, &vault_id);

    let issuer = Address::generate(&env);
    let id = client.issue(&issuer, &credential(&env, &issuer, b"a"));

    let result = client.try_push(&id, &Address::generate(&env));
    assert!(result.is_err());
}

#[test]
fn receive_push_preserves_original_id_and_issuer() {
    let (env, _owner, factory, client) = setup();
    let destination_id = env.register(VcVault, (Address::generate(&env), factory));
    let destination = VcVaultClient::new(&env, &destination_id);

    let issuer = Address::generate(&env);
    let id = client.issue(&issuer, &credential(&env, &issuer, b"a"));
    client.push(&id, &destination_id);

    let migrated = destination.get_vc(&id);
    assert_eq!(migrated.id, id);
    assert_eq!(migrated.issuer, issuer);
}

#[test]
fn receive_push_called_twice_with_same_id_does_not_duplicate_index_entry() {
    let (env, _owner, factory, client) = setup();
    let destination_id = env.register(VcVault, (Address::generate(&env), factory));
    let destination = VcVaultClient::new(&env, &destination_id);

    let issuer = Address::generate(&env);
    let id = client.issue(&issuer, &credential(&env, &issuer, b"a"));
    let vc = client.get_vc(&id);

    destination.receive_push(&client.address, &vc);
    destination.receive_push(&client.address, &vc);

    assert_eq!(destination.vc_count(), 1);
    assert_eq!(destination.list_vc_ids(), soroban_sdk::vec![&env, id]);
}

#[test]
#[should_panic]
fn receive_push_rejects_spoofed_source_vault_without_auth() {
    // No `env.mock_all_auths()` here: this test relies on real Soroban
    // authorization semantics, not the blanket bypass most tests above use.
    let env = Env::default();
    let factory = mock_factory(&env, true, 0);

    let real_vault_id = env.register(VcVault, (Address::generate(&env), factory.clone()));
    let destination_id = env.register(VcVault, (Address::generate(&env), factory));
    let destination = VcVaultClient::new(&env, &destination_id);

    // Claiming source_vault = real_vault_id with no mocked or genuine
    // authorization for it must fail: a contract address's `require_auth`
    // only succeeds when that exact contract is the one currently making
    // the call, and nothing here makes real_vault_id the caller.
    destination.receive_push(&real_vault_id, &credential(&env, &Address::generate(&env), b"x"));
}

#[test]
#[should_panic(expected = "Error(Contract, #10)")]
fn receive_push_fails_if_source_not_a_vault() {
    let (env, _owner, _factory, _client) = setup();
    let not_a_vault_factory = mock_factory(&env, false, 0);
    let destination_id = env.register(VcVault, (Address::generate(&env), not_a_vault_factory));
    let destination = VcVaultClient::new(&env, &destination_id);

    destination.receive_push(
        &Address::generate(&env),
        &credential(&env, &Address::generate(&env), b"x"),
    );
}

#[test]
fn push_authenticates_source_vault_via_real_contract_self_auth() {
    // No `env.mock_all_auths()`: only the two top-level signer auths
    // (`issuer` for `issue`, `owner_a` for `push`) are explicitly mocked.
    // The nested `receive_push` call's `source_vault.require_auth()` must
    // succeed on its own via genuine Soroban contract self-auth, proving
    // the fix works end-to-end rather than only under a global auth bypass.
    let env = Env::default();
    let factory = mock_factory(&env, true, 0);

    let owner_a = Address::generate(&env);
    let vault_a_id = env.register(VcVault, (owner_a.clone(), factory.clone()));
    let source = VcVaultClient::new(&env, &vault_a_id);

    let vault_b_id = env.register(VcVault, (Address::generate(&env), factory));
    let destination = VcVaultClient::new(&env, &vault_b_id);

    let issuer = Address::generate(&env);
    let cred = credential(&env, &issuer, b"a");

    let id = source
        .mock_auths(&[MockAuth {
            address: &issuer,
            invoke: &MockAuthInvoke {
                contract: &vault_a_id,
                fn_name: "issue",
                args: (issuer.clone(), cred.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .issue(&issuer, &cred);

    source
        .mock_auths(&[MockAuth {
            address: &owner_a,
            invoke: &MockAuthInvoke {
                contract: &vault_a_id,
                fn_name: "push",
                args: (id.clone(), vault_b_id.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .push(&id, &vault_b_id);

    assert_eq!(destination.vc_count(), 1);
    assert_eq!(destination.get_vc(&id).issuer, issuer);
}

// ---------- read-only accessors ----------

#[test]
#[should_panic(expected = "Error(Contract, #4)")]
fn get_vc_fails_if_not_found() {
    let (env, _owner, _factory, client) = setup();
    client.get_vc(&BytesN::from_array(&env, &[1u8; 32]));
}

#[test]
fn verify_vc_false_if_not_found() {
    let (env, _owner, _factory, client) = setup();
    assert!(!client.verify_vc(&BytesN::from_array(&env, &[1u8; 32])));
}

#[test]
fn list_vc_ids_empty_initially() {
    let (_env, _owner, _factory, client) = setup();
    assert_eq!(client.vc_count(), 0);
}

// ---------- payment token config ----------

#[test]
fn set_payment_token_requires_admin_auth() {
    let (env, owner, _factory, client) = setup();
    let token = Address::generate(&env);

    client.set_payment_token(&token);

    assert_eq!(env.auths()[0].0, owner);
}

#[test]
#[should_panic(expected = "Error(Contract, #9)")]
fn payment_token_fails_if_unset() {
    let (_env, _owner, _factory, client) = setup();
    client.payment_token();
}

#[test]
fn payment_token_returns_configured_value() {
    let (env, _owner, _factory, client) = setup();
    let token = Address::generate(&env);

    client.set_payment_token(&token);

    assert_eq!(client.payment_token(), token);
}

// ---------- cross-contract fee integration with the real factory ----------

#[test]
fn issue_quotes_fee_from_real_factory_and_charges_it() {
    let env = Env::default();
    env.mock_all_auths();

    let factory_admin = Address::generate(&env);
    let dummy_hash = BytesN::from_array(&env, &[0u8; 32]);
    let factory_id = env.register(super::factory::WASM, (factory_admin, dummy_hash));
    let factory_client = super::factory::Client::new(&env, &factory_id);
    factory_client.set_fee_enabled(&true);
    factory_client.set_fee_standard(&25);

    let owner = Address::generate(&env);
    let vault_id = env.register(VcVault, (owner.clone(), factory_id));
    let client = VcVaultClient::new(&env, &vault_id);

    let token_admin = Address::generate(&env);
    let token = env.register_stellar_asset_contract_v2(token_admin);
    let token_address = token.address();
    client.set_payment_token(&token_address);

    let issuer = Address::generate(&env);
    token::StellarAssetClient::new(&env, &token_address).mint(&issuer, &1000);

    client.issue(&issuer, &credential(&env, &issuer, b"real-factory"));

    let token_client = token::Client::new(&env, &token_address);
    assert_eq!(token_client.balance(&owner), 25);
    assert_eq!(token_client.balance(&issuer), 975);
}
