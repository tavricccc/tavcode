use super::*;
use serde_json::json;

#[test]
fn a_sign_in_ends_with_the_account_or_with_another_one() {
    let account = |signed_in: Option<bool>, email: Option<&str>| -> ProviderInstance {
        serde_json::from_value(json!({
            "id": "a", "name": "a", "displayName": "a", "badge": "", "driver": "claude",
            "configMode": "shared", "models": [], "signedIn": signed_in, "accountEmail": email,
        }))
        .unwrap()
    };
    let until = Instant::now();
    let first = WaitingLogin { signed_in: false, email: None, until };
    assert!(!first.finished_by(&account(Some(false), None)));
    assert!(first.finished_by(&account(Some(true), None)));
    let again = WaitingLogin { signed_in: true, email: Some("a@x".into()), until };
    assert!(!again.finished_by(&account(Some(true), Some("a@x"))));
    assert!(again.finished_by(&account(Some(true), Some("b@x"))));
}
