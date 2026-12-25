//! Alone in its process: the language is one for all threads.

use unrom_core::{keys::Keys, lang};

#[test]
fn messages_follow_the_language() {
    let error = || Keys::parse("a = b", None).err().expect("accepted").to_string();
    assert_eq!(error(), "prod.keys:1: hex inválido");
    lang::set_english(true);
    assert_eq!(error(), "prod.keys:1: invalid hex");
}
