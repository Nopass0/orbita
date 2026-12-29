//! Additional closed vocabulary for a complete, attributed FATAL write.
//! The topic describes the record only. It cannot establish a fault cause.
use super::header;

pub(in crate::runtime::console::recent) fn fatal_topic(data: &[u8]) -> u8 {
    let Some(raw) = data.strip_suffix(b"\n")
        .and_then(|s| s.rsplit(|b| *b == b'\n').find(|s| !s.trim_ascii().is_empty()))
    else {
        return 0;
    };
    let Some(("Fatal", source, message)) =
        core::str::from_utf8(raw.trim_ascii_end()).ok().and_then(header)
    else {
        return 0;
    };

    // A precise operation at the *start* of a diagnostic is more specific
    // than a source component. Never search paths, filenames or arguments
    // for words or recognize a nested Chromium header.
    let lead = message.split_once(':').map_or(message, |(lead, _)| lead);
    match lead {
        "execv failed" | "execvp failed" | "execve failed" | "execvpe failed" => return 1,
        "Failed to launch zygote" | "Failed to fork zygote process" => return 2,
        "No usable sandbox!" => return 3,
        "Failed to move to new namespace" => return 4,
        "Failed to create shared memory" => return 5,
        "Invalid file descriptor to ICU data received." => return 6,
        "Failed to load V8 startup snapshot" => return 7,
        "Failed to launch child process" => return 8,
        "chdir failed" => return 9,
        "dup2 failed" | "Failed to remap file descriptors" => return 10,
        _ => {}
    }

    // Exact Chromium filenames only. No fragment of a client-controlled
    // path or line number is ever copied into the receipt.
    match source.rsplit('/').next().unwrap_or_default() {
        "zygote_host_impl_linux.cc" | "zygote_communication_linux.cc"
        | "zygote_linux.cc" | "zygote_main_linux.cc" | "zygote_main.cc" => 2,
        "sandbox_linux.cc" | "sandbox_seccomp_bpf_linux.cc" | "sandbox_ipc_linux.cc"
        | "sandbox_host_linux.cc" | "setuid_sandbox_client.cc" | "setuid_sandbox_host.cc" => 3,
        "namespace_sandbox.cc" | "namespace_utils.cc" => 4,
        "platform_shared_memory_region_posix.cc" | "shared_memory_posix.cc"
        | "shared_memory_tracker.cc" => 5,
        "icu_util.cc" => 6,
        "v8_context_snapshot.cc" | "snapshot_loader.cc" => 7,
        "launch_posix.cc" | "child_process_launcher_helper_linux.cc"
        | "browser_child_process_host_impl.cc" => 8,
        "file_descriptor_shuffle.cc" | "file_descriptor_store.cc" => 10,
        "resource_bundle.cc" | "resource_bundle_linux.cc" | "data_pack.cc" => 11,
        "crashpad_client_linux.cc" | "crashpad_linux.cc" | "crashpad.cc" => 12,
        "native_library_posix.cc" | "native_library_linux.cc" => 13,
        "process_singleton_posix.cc" => 14,
        "proc_util.cc" | "proc_maps_linux.cc" => 15,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_final_complete_fatal_header_and_exact_lead_select_a_topic() {
        for (text, topic) in [
            ("[FATAL:private.cc(42)] execvp failed: /home/user/private-49177", 1),
            ("[FATAL:zygote_host_impl_linux.cc:32] Check failed: ignored", 2),
            ("[FATAL:../../base/launch_posix.cc(5)] Failed to move to new namespace: missing", 4),
            ("[FATAL:sandbox_linux.cc(2)] No usable sandbox!", 3),
            ("[FATAL:platform_shared_memory_region_posix.cc:12] Check failed", 5),
            ("[FATAL:icu_util.cc(3)] Invalid file descriptor to ICU data received.", 6),
            ("[FATAL:private.cc(3)] Failed to load V8 startup snapshot: refused", 7),
            ("[FATAL:base/process/launch_posix.cc:5] Check failed: false", 8),
            ("[FATAL:private.cc(2)] chdir failed: No such file or directory", 9),
            ("[FATAL:launch_posix.cc(9)] dup2 failed: refused", 10),
            ("[FATAL:resource_bundle.cc(1)] Check failed: false", 11),
            ("[FATAL:crashpad_client_linux.cc(1)] missing", 12),
            ("[FATAL:native_library_posix.cc(1)] missing", 13),
            ("[FATAL:process_singleton_posix.cc:42] missing", 14),
            ("[FATAL:proc_maps_linux.cc(4)] Check failed", 15),
            ("[FATAL:private.cc(2)] /home/execvp failed: ignored", 0),
            ("[ERROR:zygote_linux.cc(3)] execve failed", 0),
            ("[FATAL:zygote_linux.cc(3)]\n[INFO:zygote_linux.cc(5)] done", 0),
            ("[FATAL:private.cc(1)] [FATAL:zygote_linux.cc(2)]", 0),
            ("[FATAL:fake_zygote_linux.cc(1)] private", 0),
            ("[FATAL:private.cc(1)] execvp failed silently: ignored", 0),
            ("[FATAL:zygote_linux.cc(1)] \u{202e}refused", 0),
        ] {
            let line = alloc::format!("{text}\n");
            assert_eq!(fatal_topic(line.as_bytes()), topic);
        }
        assert_eq!(fatal_topic(b"[FATAL:data_pack.cc(9)] no newline"), 0);
        assert_eq!(fatal_topic(b"[FATAL:data_pack.cc(9)] invalid\xff\n"), 0);
    }
}
