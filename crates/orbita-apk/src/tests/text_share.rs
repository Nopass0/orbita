use super::*;

const ECHO: &[u8] = include_bytes!("../../tests/echo/Echo.apk");

#[test]
fn exported_send_target_runs_only_on_one_confirmed_text_and_returns_app_local_data() {
    let pkg = Package::inspect(ECHO.to_vec()).unwrap();
    assert!(pkg.share_only());
    assert_eq!(pkg.info().launcher, None);
    assert_eq!(
        pkg.info().text_receiver.as_deref(),
        Some("dev.orbita.echo.EchoActivity")
    );
    assert_eq!(pkg.installable(), Ok(()));
    assert!(Shortcut::inspect(ECHO, "dev.orbita.echo", "en").is_err());
    let target = Shortcut::entry(ECHO, "dev.orbita.echo", "en").unwrap();
    assert!(target.text_receiver);
    assert_eq!(target.label, pkg.info().label);
    assert!(Shortcut::entry(ECHO, "dev.orbita.counter", "en").is_err());
    for line in ["Привет", "🌊 Sea", "https://example.org/"] {
        let reply = pkg.send_text(line).unwrap();
        assert_eq!(reply.text, Some(format!("Echo: {line}")));
        let message = reply.message.unwrap();
        assert_eq!(message.text, "Message received");
        assert!(!message.long);
    }
    assert_eq!(pkg.launch().err(), Some(Error::Launcher));
}

#[test]
fn text_share_rejects_missing_oversized_and_unsafe_text_or_changed_package() {
    let pkg = Package::inspect(ECHO.to_vec()).unwrap();
    for text in ["", " ", "\n", "\0x", "a\u{202e}b", "\u{2066}"] {
        assert_eq!(pkg.send_text(text).err(), Some(Error::State));
    }
    assert_eq!(pkg.send_text(&"x".repeat(257)).err(), Some(Error::State));
    assert_eq!(pkg.send_text(&"🌊".repeat(129)).err(), Some(Error::State));
    assert_eq!(pkg.send_text(&"x".repeat(256)).err(), Some(Error::State)); // Reply exceeds budget.
    let pkg = Package::inspect(COUNTER.to_vec()).unwrap();
    assert_eq!(pkg.send_text("a").err(), Some(Error::Framework));
    let mut modified = ECHO.to_vec();
    modified[10] ^= 1;
    let pkg = Package::inspect(modified).unwrap();
    assert_eq!(pkg.send_text("a").err(), Some(Error::SignerInvalid));
}
