//! Fixed categories of the final attributed ERROR. A label describes the
//! diagnostic, never the cause of the next exception. Return zero for an
//! unrecognized message and source, without copying any client bytes.

use super::header;

pub(in crate::runtime::console::recent) fn error_topic(data: &[u8]) -> u8 {
    let Some(raw) = data.strip_suffix(b"\n").and_then(|s| {
        s.rsplit(|b| *b == b'\n')
            .find(|s| !s.trim_ascii().is_empty())
    }) else {
        return 0;
    };
    let Some(("Error", source, message)) = core::str::from_utf8(raw.trim_ascii_end())
        .ok()
        .and_then(header)
    else {
        return 0;
    };

    classify(source, message)
}

pub(super) fn classify(source: &str, message: &str) -> u8 {
    // Exact linker diagnostics, anchored at the beginning or after a colon.
    // Never interpret a header embedded in the message as another writer.
    if !message.starts_with('[') {
        for part in message.split(": ") {
            match part {
                "invalid ORBIMG library" => return 32,
                "invalid ELF header" | "wrong ELF class" | "ELF file too short"
                | "file too short" => return 33,
                "cannot open shared object file" => return 34,
                "failed to map segment from shared object"
                | "cannot change memory protections"
                | "cannot make segment writable for relocation"
                | "cannot restore segment prot after reloc" => return 35,
                "undefined symbol" | "symbol lookup error" | "dlsym failed" => return 36,
                "cannot allocate memory in static TLS block" => return 37,
                _ => {}
            }
        }
        let lead = message.split_once(':').map_or(message, |(first, _)| first);
        match lead {
            "dlopen failed"
            | "dlopen() failed"
            | "Failed to load native library"
            | "Failed to load library"
            | "Failed to load shared library" => return 38,
            "Failed to load widget"
            | "Failed to load widgets"
            | "Failed to load widget library" => return 39,
            _ => {}
        }
    }

    // Check only exact components of the structured source field. A filename
    // or path quoted within the message never determines a source category.
    let (file, directory) = source
        .rsplit_once('/')
        .map_or((source, ""), |(dir, file)| (file, dir));
    match file {
        "native_library_posix.cc" | "native_library_linux.cc" | "native_library.cc" => return 40,
        "widget_loader.cc" | "widget_library.cc" | "widget_manager.cc" => return 41,
        "resource_bundle.cc" | "resource_bundle_linux.cc" | "data_pack.cc" => return 42,
        "v8_context_snapshot.cc" | "snapshot_loader.cc" | "v8_initializer.cc" => return 43,
        "icu_util.cc" | "l10n_util.cc" => return 44,
        "process_singleton_posix.cc" | "profile_manager.cc" => return 45,
        "crashpad_client_linux.cc" | "crashpad_linux.cc" | "crashpad.cc" => return 46,
        "browser_main_loop.cc"
        | "browser_main_runner_impl.cc"
        | "chrome_browser_main.cc"
        | "chrome_browser_main_linux.cc"
        | "startup_browser_creator.cc" => return 47,
        _ => {}
    }
    for component in directory.rsplit('/') {
        match component {
            "widgets" | "widget" => return 41,
            "resources" | "resource_bundle" => return 42,
            "extensions" | "plugins" => return 48,
            "sandbox" | "seccomp" => return 49,
            "renderer" | "render_process" => return 50,
            "sql" | "sqlite" | "leveldb" => return 51,
            _ => {}
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_last_error_records_produce_a_closed_topic() {
        for (text, expected) in [
            ("[ERROR:private.cc(1)] module: invalid ORBIMG library", 32),
            ("[ERROR:private.cc(2)] wrong ELF class: ELFCLASS32", 33),
            (
                "[ERROR:private.cc(3)] x: cannot open shared object file: missing",
                34,
            ),
            (
                "[ERROR:private.cc(4)] failed to map segment from shared object",
                35,
            ),
            (
                "[ERROR:private.cc(5)] module: undefined symbol: private",
                36,
            ),
            (
                "[ERROR:private.cc(6)] cannot allocate memory in static TLS block",
                37,
            ),
            ("[ERROR:private.cc(7)] dlopen failed: redacted", 38),
            ("[ERROR:private.cc(8)] Failed to load widget: redacted", 39),
            ("[ERROR:native_library_posix.cc(6)] unrelated", 40),
            ("[ERROR:../vendor/widgets/provider.cc:7] unrelated", 41),
            (
                "[2:3:1024/193045.123:ERROR:resources/provider.cc(8)] unrelated",
                42,
            ),
            ("[ERROR:snapshot_loader.cc(4)] other", 43),
            ("[ERROR:icu_util.cc:78] other", 44),
            ("[ERROR:profile_manager.cc(10)] other", 45),
            ("[ERROR:crashpad.cc:6] other", 46),
            ("[ERROR:chrome_browser_main_linux.cc:6] other", 47),
            ("[ERROR:plugins/example.cc:6] other", 48),
            ("[ERROR:lib/seccomp/example.cc:6] other", 49),
            ("[ERROR:lib/renderer/example.cc:6] other", 50),
            ("[ERROR:lib/leveldb/example.cc:6] other", 51),
            ("[FATAL:widgets/index.cc:7] invalid ORBIMG library", 0),
            ("[WARNING:widget_loader.cc(1)] dlopen failed", 0),
            (
                "[ERROR:widgets/host.cc(1)] x\n[INFO:widget_manager.cc(1)] y",
                0,
            ),
            (
                "[ERROR:opaque.cc(1)] [ERROR:widgets/host.cc(1)] x: invalid ELF header",
                0,
            ),
            (
                "[ERROR:fake_widget_loader.cc(1)] /private/widgets/data.cc",
                0,
            ),
            ("[ERROR:opaque.cc(1)] /home/invalid ELF header: private", 0),
            ("[ERROR:not_widgets/data.cc(1)] undefined symbol table", 0),
            ("[ERROR:opaque.cc(1)] dlopen failed elsewhere: payload", 0),
            ("[ERROR:host/../widgets/data.cc(1)] malformed", 0),
        ] {
            let line = alloc::format!("{text}\n");
            assert_eq!(error_topic(line.as_bytes()), expected, "{text}");
        }
        assert_eq!(error_topic(b"[ERROR:widget_loader.cc(1)] incomplete"), 0);
        assert_eq!(error_topic(b"[ERROR:widget_loader.cc(1)] invalid\xff\n"), 0);
    }
}
