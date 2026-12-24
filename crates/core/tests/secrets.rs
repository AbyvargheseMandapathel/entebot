use kochukunj_core::store::Store;

#[test]
fn keys_are_encrypted_and_round_trip() {
    let s = Store::open(":memory:").unwrap();
    s.set_secret("openai", "sk-secret-123").unwrap();
    assert_eq!(s.secret("openai").as_deref(), Some("sk-secret-123"));
    assert!(s.has_secret("openai"));
    assert!(s.setting("key.openai").is_none(), "no plaintext copy may remain");
    let sealed = s.setting("vault.sealed").expect("the vault is saved");
    assert!(!sealed.contains("sk-secret-123"), "the saved vault holds ciphertext only");
    s.delete_secret("openai").unwrap();
    assert!(!s.has_secret("openai"));
}

#[test]
fn an_old_plaintext_key_moves_into_the_vault_when_read() {
    let s = Store::open(":memory:").unwrap();
    s.set_setting("key.groq", "gsk-old").unwrap();
    assert_eq!(s.secret("groq").as_deref(), Some("gsk-old"));
    assert!(s.setting("key.groq").is_none(), "the plaintext copy is removed");
    assert_eq!(s.secret("groq").as_deref(), Some("gsk-old"), "and it is still readable");
}
