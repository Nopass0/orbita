use super::*;

const ECHO: &[u8] = include_bytes!("../../tests/echo/Echo.apk");
const SENDER: &[u8] = include_bytes!("../../tests/shareout/ShareOut.apk");

#[test]
fn shareout_requires_opt_in_and_hands_off_the_exact_string_on_both_d8_paths() {
    let sender = Package::inspect(SENDER.to_vec()).unwrap();
    assert!(!sender.accepts_text());
    assert!(sender.info().permissions.is_empty());
    let mut app = sender.launch().unwrap();
    let echo = Package::inspect(ECHO.to_vec()).unwrap();
    for (button, line) in [(1, "Записка 🌊"), (2, "https://example.org/note")] {
        app.replace_text(0, "").unwrap();
        assert_eq!(app.click_for_handoff(button), Ok(None));
        app.replace_text(0, line).unwrap();
        assert_eq!(app.click(button), Err(Error::State));
        assert_eq!(app.click_for_link(button), Err(Error::State));
        let Some(ExternalIntent::ShareText(request)) = app.click_for_handoff(button).unwrap()
        else {
            panic!("expected a text picker request");
        };
        // The chooser branch writes "changed" to the original Intent
        // after startActivity. Editing the sender afterwards is independent too.
        app.replace_text(0, "edited").unwrap();
        assert_eq!(request.as_str(), line);
        assert!(!format!("{request:?}").contains(line));
        assert_eq!(app.views()[0].text, "edited");
        assert_eq!(app.depth(), 1);
        assert!(!app.needs_save());
        let reply = echo.send_text(request.as_str()).unwrap();
        assert_eq!(reply.text, Some(format!("Echo: {line}")));
    }
}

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

const RELAY: &[u8] = include_bytes!("../../tests/relay/Relay.apk");

#[test]
fn a_dual_entry_gets_only_the_confirmed_text_and_owns_its_clipboard() {
    let package = || Package::inspect(RELAY.to_vec()).unwrap();
    let shortcut = Shortcut::inspect(RELAY, "dev.orbita.relay", "en").unwrap();
    assert!(shortcut.accepts_text);
    assert!(!shortcut.text_receiver);
    assert!(package().accepts_text());
    assert!(!package().share_only());
    assert_eq!(package().send_text("a").err(), Some(Error::Framework));
    let main = package().launch().unwrap();
    assert_eq!(main.views()[0].text, "Share a note");
    let mut app = package().launch_text("Ветер 🌊").unwrap();
    assert_eq!(app.views().len(), 3);
    assert_eq!(app.views()[0].text, "Note\nВетер 🌊");
    assert_eq!(app.views()[1].weight, 0.75);
    assert_eq!(app.views()[2].weight, 0.25);
    app.click(1).unwrap();
    assert_eq!(app.views()[0].text, "Private\nВетер 🌊");
    assert_eq!(
        app.click_for_handoff(2).err(),
        Some(Error::TargetUnavailable)
    );
    assert_eq!(app.views()[0].text, "Private\nВетер 🌊");
    assert_eq!(package().launch().unwrap().views()[0].text, "Share a note");
}

#[test]
fn an_interactive_share_cannot_target_a_headless_receiver_or_change_bytes() {
    let package = || Package::inspect(RELAY.to_vec()).unwrap();
    for text in ["", "   ", "a\nb", "\u{202e}", &"x".repeat(257)] {
        assert_eq!(package().launch_text(text).err(), Some(Error::State));
    }
    for bytes in [ECHO, COUNTER] {
        let pkg = Package::inspect(bytes.to_vec()).unwrap();
        assert_eq!(pkg.launch_text("x").err(), Some(Error::Framework));
    }
    let mut changed = RELAY.to_vec();
    changed[10] ^= 1;
    let pkg = Package::inspect(changed).unwrap();
    assert_eq!(pkg.launch_text("hello").err(), Some(Error::SignerInvalid));
}

#[test]
#[ignore = "requires the original 1.0 release APK"]
fn original_youtube_link_copier_runs_the_dex_share_receiver() {
    extern crate std;
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(std::env::var_os("ORBITA_YOUTUBE_LINK_COPIER_APK").unwrap()).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        "8d753e31c6b6327e65b23f4745c9b983bf4471b6eb7147c8a8d23a4d06b7cb87"
    );
    // A modified archive with a real package name must never reach the
    // receiver. Changing the timestamp preserves ZIP members and DEX bytes.
    let mut changed = bytes.clone();
    changed[10] ^= 1;
    let changed = Package::inspect(changed).unwrap();
    assert_eq!(changed.send_text("hello").err(), Some(Error::SignerInvalid));
    let pkg = Package::inspect(bytes).unwrap();
    assert!(pkg.share_only());
    assert_eq!(pkg.installable(), Ok(()));
    for (input, expected) in [
        (
            "Video https://youtu.be/abcdefghijk?si=ufL_xY",
            Some("https://www.youtube.com/watch?v=abcdefghijk"),
        ),
        ("text only", None),
        ("https://youtu.be/a%2", None),
        (
            "https://www.youtube.com/watch?v=abcdeFGHIjk&t=90&si=Hello",
            Some("https://www.youtube.com/watch?v=abcdeFGHIjk&t=90"),
        ),
        (
            "youtube.com/shorts/uVwxy-z_123",
            Some("https://www.youtube.com/shorts/uVwxy-z_123"),
        ),
        (
            "https://www.youtube.com/@channel/videos",
            Some("https://www.youtube.com/@channel/videos"),
        ),
    ] {
        let reply = pkg.send_text(input).unwrap();
        assert_eq!(reply.text.as_deref(), expected);
        let message = reply.message.unwrap();
        if expected.is_some() {
            assert_eq!(message.text, "✓ Ссылка скопирована");
            assert_eq!(message.colors.len(), 2);
        } else {
            assert_eq!(message.text, "Ссылка YouTube не найдена");
            assert!(message.colors.is_empty());
        }
    }
}
