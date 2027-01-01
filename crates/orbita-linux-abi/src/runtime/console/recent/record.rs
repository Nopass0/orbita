//! Fixed, local labels only. No original source paths, line numbers, message
//! text, identifiers or numeric errno values leave the diagnostic window.
use core::fmt;

pub(super) enum Tag {
    Blank,
    Clipped,
    Fragment,
    Opaque,
    Log(&'static str, &'static str, &'static str),
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Blank => f.write_str("Blank"),
            Self::Clipped => f.write_str("Clipped"),
            Self::Fragment => f.write_str("Fragment"),
            Self::Opaque => f.write_str("Opaque"),
            Self::Log(level, source, reason) => write!(f, "{level}/{source}/{reason}"),
        }
    }
}

pub(super) fn classify(bytes: &[u8], clipped: bool, joined: bool) -> Tag {
    let mut lines = bytes.rsplit(|b| *b == b'\n');
    let Some(raw) = lines.find(|line| !line.trim_ascii().is_empty()) else {
        return Tag::Blank;
    };
    if lines.next().is_none() {
        if clipped {
            return Tag::Clipped;
        }
        if joined {
            return Tag::Fragment;
        }
    }
    // Interpret a source only in a complete Chromium header at the start of
    // this line. Message text resembling a header is not a second record.
    let Ok(line) = core::str::from_utf8(raw.trim_ascii_end()) else {
        return Tag::Opaque;
    };
    let Some((level, source, msg)) = header(line) else {
        return Tag::Opaque;
    };
    Tag::Log(level, domain(source), reason(msg))
}

#[cfg(all(feature = "source-outcome", not(feature = "tools")))]
mod error;
#[cfg(all(feature = "source-outcome", not(feature = "tools")))]
mod fatal;

#[cfg(all(feature = "source-outcome", not(feature = "tools")))]
pub(super) use error::error_topic;
#[cfg(all(feature = "source-outcome", not(feature = "tools")))]
pub(super) use fatal::fatal_topic;

fn digits(s: &str) -> bool {
    (1..=10).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

fn header(line: &str) -> Option<(&'static str, &str, &str)> {
    parse_header(line, false)
}

#[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
pub(super) fn startup(line: &str, details: &mut [u32; 2]) -> Tag {
    let Some((level, source, msg)) = parse_header(line, true) else {
        return Tag::Opaque;
    };
    // Share the last-error vocabulary, retaining neither the text nor
    // which application call produced a category. A FATAL has its own
    // vocabulary and cannot supply an ERROR topic.
    let why = reason(msg);
    if matches!(level, "Error" | "Fatal")
        && let Some(index) = super::REASONS.iter().position(|&r| r == why)
    {
        details[0] |= 1 << index;
    }
    if level == "Error"
        && let code @ 32..=63 = error::classify(source, msg)
    {
        details[1] |= 1 << (code - 32);
    }
    Tag::Log(level, domain(source), why)
}

fn parse_header(line: &str, allow_pid_only: bool) -> Option<(&'static str, &str, &str)> {
    if line.chars().any(|c| c.is_control() && c != '\t'
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
        return None;
    }
    let (head, msg) = line.strip_prefix('[')?.split_once(']')?;
    if head.len() > 240 || !msg.is_empty() && !msg.starts_with(' ') {
        return None;
    }
    let (first, rest) = head.split_once(':')?;
    let (level, source) = if digits(first) {
        let (field, rest) = rest.split_once(':')?;
        let (when, rest) = if digits(field) {
            rest.split_once(':')?
        } else if allow_pid_only {
            (field, rest)
        } else {
            return None;
        };
        let (date, time) = when.split_once('/')?;
        let (seconds, fraction) = time.split_once('.')?;
        if !digits(date)
            || date.len() != 4
            || !digits(seconds)
            || seconds.len() != 6
            || !digits(fraction)
        {
            return None;
        }
        rest.split_once(':')?
    } else {
        (first, rest)
    };
    let level = match level {
        "FATAL" => "Fatal",
        "ERROR" => "Error",
        "WARNING" => "Warning",
        "INFO" => "Info",
        _ => return None,
    };
    let (path, line) = if let Some(site) = source.strip_suffix(')') {
        site.rsplit_once('(')?
    } else {
        source.rsplit_once(':')?
    };
    let path = path.trim_start_matches("../");
    if !digits(line)
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
        || path.split('/').any(|p| matches!(p, "" | "." | ".."))
        || !matches!(path.rsplit_once('.')?.1, "cc" | "cpp" | "h" | "c" | "mm")
    {
        return None;
    }
    Some((level, path, msg.trim_ascii_start()))
}

fn domain(path: &str) -> &'static str {
    let file = path.rsplit('/').next().unwrap_or_default();
    let stem = file.rsplit_once('.').map_or(file, |pair| pair.0);
    match stem {
        "zygote_host_impl_linux"
        | "zygote_communication_linux"
        | "zygote_linux"
        | "zygote_main_linux"
        | "launch_posix"
        | "child_process_launcher_helper_linux"
        | "browser_child_process_host_impl" => "Process",
        "platform_thread_linux"
        | "platform_thread_posix"
        | "thread_helpers"
        | "thread_type_delegate"
        | "thread_type_delegate_broker" => "Thread",
        "proc_util"
        | "credentials"
        | "namespace_sandbox"
        | "sandbox_linux"
        | "sandbox_seccomp_bpf_linux" => "Sandbox",
        "bus" | "object_proxy" | "dbus_thread_manager" => "Dbus",
        "channel_posix" | "ipc_channel_mojo" | "node_controller" | "node_channel"
        | "broker_posix" | "connector" => "Ipc",
        "partition_root"
        | "shared_memory_tracker"
        | "platform_shared_memory_region_posix"
        | "shared_memory_posix"
        | "page_allocator" => "Memory",
        "file_posix"
        | "file_util_posix"
        | "important_file_writer"
        | "memory_mapped_file_posix"
        | "process_singleton_posix" => "Files",
        "gpu_init"
        | "gpu_process_host"
        | "gpu_data_manager_impl_private"
        | "viz_main_impl"
        | "display_compositor" => "Graphics",
        "render_process_host_impl"
        | "render_frame_host_impl"
        | "render_thread_impl"
        | "renderer_main"
        | "render_widget_host_impl" => "Renderer",
        "network_service"
        | "network_context"
        | "network_service_instance_impl"
        | "host_resolver_manager" => "Network",
        "v8_initializer"
        | "v8_init"
        | "v8_platform"
        | "gin_isolate_holder"
        | "v8_context_snapshot"
        | "isolate_holder" => "V8",
        _ if stem.starts_with("wayland_") => "Wayland",
        _ => match path.split('/').next().unwrap_or_default() {
            "base" => "Base",
            "chrome" | "content" => "Browser",
            "components" => "Component",
            "dbus" => "Dbus",
            "gpu" | "viz" => "Graphics",
            "ipc" | "mojo" | "ipcz" => "Ipc",
            "media" => "Media",
            "net" => "Network",
            "sandbox" => "Sandbox",
            "services" => "Service",
            "ui" => "Ui",
            "v8" | "gin" => "V8",
            _ => "Other",
        },
    }
}

fn reason(msg: &str) -> &'static str {
    for (phrase, tag) in [
        ("No such file or directory", "Missing"),
        ("No such process", "Gone"),
        ("Not a directory", "NotDirectory"),
        ("Permission denied", "Denied"),
        ("Operation not permitted", "Forbidden"),
        ("Invalid argument", "Invalid"),
        ("Bad file descriptor", "Descriptor"),
        ("Too many open files", "FileLimit"),
        ("No space left on device", "Storage"),
        ("Cannot allocate memory", "Allocation"),
        ("Function not implemented", "Unsupported"),
        ("Operation not supported", "Unsupported"),
        ("Connection refused", "Refused"),
        ("Connection reset by peer", "Reset"),
        ("Broken pipe", "Pipe"),
        ("Resource temporarily unavailable", "Retry"),
        ("Failed to connect", "Connect"),
        ("timed out", "Timeout"),
        ("Check failed:", "Check"),
        ("CHECK failed:", "Check"),
    ] {
        if msg.contains(phrase) {
            return tag;
        }
    }
    "Other"
}
