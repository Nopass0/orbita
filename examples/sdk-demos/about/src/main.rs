//! Native «О системе» GUI application built on Orbita SDK views.
//!
//! Publishes live OS facts into the markup-defined view and reacts to the
//! registered refresh/save actions. With no window available (foreground
//! terminal or CI) it prints a short `about: ...` summary and exits with 0.

use orbita_sdk::sys::{net, os, time};
use orbita_sdk::view::{Event, Ui, ViewError};

/// Registered action identifiers, in the order declared to the view.
const ACTIONS: [&str; 2] = ["about.refresh", "about.save"];

/// File written when the user saves the report.
const REPORT_PATH: &str = "/home/about-info.txt";

/// Limits for dynamic labels so `VIEW_TEXT` stays within its 256-byte cap.
const MAX_LABEL_CHARS: usize = 100;
const MAX_LABEL_BYTES: usize = 200;

const STATUS_INITIAL: &str = "Готово · нажмите «Обновить»";
const STATUS_SAVED: &str = "Отчёт сохранён · /home/about-info.txt";
const STATUS_SAVE_FAILED: &str = "Ошибка записи отчёта";

/// Parsed fields of `os::info()`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct OsFacts {
    /// System name before the first `|`.
    system: String,
    /// Renderer name from `renderer=...` (empty when absent).
    renderer: String,
    /// CPU count from `cpus=...` (0 when absent or invalid).
    cpus: u32,
    /// Heap size in 4 KiB pages from `heap_pages=...`.
    heap_pages: Option<u64>,
    ram: Option<os::Ram>,
}

/// Parse `Orbita OS 0.1.0 x86_64-uefi | renderer=... | cpus=4 | heap_pages=32768`.
fn parse_os_info(raw: &str) -> OsFacts {
    let mut parts = raw.split('|');
    let mut facts = OsFacts {
        system: parts.next().unwrap_or("").trim().to_string(),
        ram: os::Ram::from_info(raw),
        ..OsFacts::default()
    };
    for part in parts {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "renderer" => facts.renderer = value.to_string(),
            "cpus" => facts.cpus = value.parse::<u32>().unwrap_or(0),
            "heap_pages" => facts.heap_pages = value.parse::<u64>().ok(),
            _ => {}
        }
    }
    facts
}

/// Convert 4 KiB heap pages to whole MiB when aligned, otherwise KiB.
fn format_heap_pages(heap_pages: u64) -> String {
    let kib = heap_pages.saturating_mul(4);
    if kib % 1024 == 0 {
        format!("{} МиБ", kib / 1024)
    } else {
        format!("{kib} КиБ")
    }
}

/// Human-readable memory size, or `неизвестно` when the kernel omitted it.
fn format_memory(heap_pages: Option<u64>) -> String {
    match heap_pages {
        Some(pages) => format_heap_pages(pages),
        None => "неизвестно".to_string(),
    }
}

/// Russian plural form of «ядро» for `cpus`.
fn cpu_word(cpus: u32) -> &'static str {
    let last_two = cpus % 100;
    let last = cpus % 10;
    if (11..=14).contains(&last_two) {
        "ядер"
    } else if last == 1 {
        "ядро"
    } else if (2..=4).contains(&last) {
        "ядра"
    } else {
        "ядер"
    }
}

/// CPU count with Russian pluralization; zero means unknown.
fn format_cpu(cpus: u32) -> String {
    if cpus == 0 {
        "неизвестно".to_string()
    } else {
        format!("{cpus} {}", cpu_word(cpus))
    }
}

/// Short network summary: the first two non-empty interface summaries.
fn summarize_network<'a, I>(interfaces: I) -> String
where
    I: IntoIterator<Item = &'a str>,
{
    let mut picked = interfaces
        .into_iter()
        .map(str::trim)
        .filter(|summary| !summary.is_empty());
    let Some(first) = picked.next() else {
        return "нет интерфейсов".to_string();
    };
    match picked.next() {
        Some(second) => format!("{first}; {second}"),
        None => first.to_string(),
    }
}

/// Trim a label to at most `max_chars` characters and `max_bytes` UTF-8 bytes.
fn clamp_text(value: &str, max_chars: usize, max_bytes: usize) -> String {
    let mut out = String::new();
    let mut chars = 0usize;
    for ch in value.chars() {
        if chars >= max_chars || out.len() + ch.len_utf8() > max_bytes {
            break;
        }
        out.push(ch);
        chars += 1;
    }
    out
}

/// Keep one report value on a single line.
fn report_value(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_string()
}

/// One consistent snapshot of the OS and network facts shown in the window.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    facts: OsFacts,
    memory: String,
    network: String,
    uptime_secs: u64,
}

impl Snapshot {
    /// Build a snapshot from raw `os::info()` text, interface summaries, and
    /// a monotonic millisecond timestamp.
    fn from_raw(raw_os_info: &str, interfaces: &[String], now_ms: u64) -> Self {
        let facts = parse_os_info(raw_os_info);
        let memory = match facts.ram {
            Some(ram) => format!("{} МиБ", ram.mib()),
            None => format_memory(facts.heap_pages),
        };
        let network = summarize_network(interfaces.iter().map(String::as_str));
        Self {
            facts,
            memory,
            network,
            uptime_secs: now_ms / 1000,
        }
    }

    /// Read live information through the SDK.
    fn collect() -> Self {
        let raw = os::info();
        let interfaces: Vec<String> = net::interfaces().into_iter().map(|i| i.summary).collect();
        Self::from_raw(&raw, &interfaces, time::now_ms())
    }

    fn system_name(&self) -> &str {
        non_empty(&self.facts.system)
    }

    fn renderer_name(&self) -> &str {
        non_empty(&self.facts.renderer)
    }

    fn system_label(&self) -> String {
        format!("Система · {}", self.system_name())
    }

    fn renderer_label(&self) -> String {
        format!("Графика · {}", self.renderer_name())
    }

    fn cpu_label(&self) -> String {
        format!("Процессор · {}", format_cpu(self.facts.cpus))
    }

    fn memory_label(&self) -> String {
        let title = match self.facts.ram {
            Some(os::Ram::BootUsable(_)) => "При старте",
            None if self.facts.heap_pages.is_some() => "Куча ядра",
            _ => "Память",
        };
        format!("{title} · {}", self.memory)
    }

    fn network_label(&self) -> String {
        format!("Сеть · {}", self.network)
    }

    /// Build the `key=value` report written to [`REPORT_PATH`].
    fn format_report(&self) -> String {
        let heap_pages = self
            .facts
            .heap_pages
            .map(|pages| pages.to_string())
            .unwrap_or_default();
        format!(
            "system={}\nrenderer={}\ncpus={}\nmemory={}\nheap_pages={}\nnetwork={}\nuptime_secs={}\n",
            report_value(self.system_name()),
            report_value(self.renderer_name()),
            self.facts.cpus,
            report_value(&self.memory),
            heap_pages,
            report_value(&self.network),
            self.uptime_secs,
        )
    }

    /// One-line summary printed when no window can be opened.
    fn fallback_summary(&self) -> String {
        format!(
            "about: {} | {} | {} | {} | {}",
            self.system_name(),
            self.renderer_name(),
            format_cpu(self.facts.cpus),
            self.memory,
            self.network,
        )
    }
}

fn non_empty(value: &str) -> &str {
    if value.trim().is_empty() {
        "неизвестно"
    } else {
        value
    }
}

/// Format the status shown after a manual refresh.
fn status_refreshed(uptime_secs: u64) -> String {
    format!("Обновлено · {uptime_secs} с")
}

/// Publish one dynamic label, safely truncated for the view's byte limit.
fn put(ui: &mut Ui, id: &str, value: &str) {
    ui.text(id, clamp_text(value, MAX_LABEL_CHARS, MAX_LABEL_BYTES));
}

fn run() -> i32 {
    let result = orbita_sdk::window!("О системе")
        .images(&[("logo", include_bytes!("../assets/logo.png"))])
        .actions(&ACTIONS)
        .run(|event, ui| {
            let snapshot = Snapshot::collect();
            let status = match event {
                Event::Mount => STATUS_INITIAL.to_string(),
                Event::Action("about.refresh") => status_refreshed(snapshot.uptime_secs),
                Event::Action("about.save") => match std::fs::write(REPORT_PATH, snapshot.format_report()) {
                    Ok(()) => STATUS_SAVED.to_string(),
                    Err(_) => STATUS_SAVE_FAILED.to_string(),
                },
                _ => return,
            };
            put(ui, "system", &snapshot.system_label());
            put(ui, "renderer", &snapshot.renderer_label());
            put(ui, "cpu", &snapshot.cpu_label());
            put(ui, "memory", &snapshot.memory_label());
            put(ui, "network", &snapshot.network_label());
            put(ui, "status", &status);
        });
    match result {
        Ok(()) => 0,
        Err(ViewError::Unavailable) => {
            put_stdout(&clamp_text(
                &Snapshot::collect().fallback_summary(),
                MAX_LABEL_CHARS,
                MAX_LABEL_BYTES,
            ));
            0
        }
        Err(_) => 1,
    }
}

fn put_stdout(line: &str) {
    println!("{line}");
}

fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(run() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_os_info_fields() {
        let facts = parse_os_info(
            "Orbita OS 0.1.0 x86_64-uefi | renderer=software-framebuffer | cpus=4 | heap_pages=32768",
        );
        assert_eq!(facts.system, "Orbita OS 0.1.0 x86_64-uefi");
        assert_eq!(facts.renderer, "software-framebuffer");
        assert_eq!(facts.cpus, 4);
        assert_eq!(facts.heap_pages, Some(32768));
    }

    #[test]
    fn parses_os_info_with_spaces_and_unknown_keys() {
        let facts = parse_os_info("  Orbita OS 0.1 | cpus = 2 | renderer = virtio-gpu | extra=1 ");
        assert_eq!(facts.system, "Orbita OS 0.1");
        assert_eq!(facts.renderer, "virtio-gpu");
        assert_eq!(facts.cpus, 2);
        assert_eq!(facts.heap_pages, None);
    }

    #[test]
    fn os_info_defaults_on_empty_or_garbage() {
        let empty = parse_os_info("");
        assert_eq!(empty, OsFacts::default());
        let partial = parse_os_info("Orbita OS | renderer= | cpus=many | heap_pages=");
        assert_eq!(partial.system, "Orbita OS");
        assert_eq!(partial.renderer, "");
        assert_eq!(partial.cpus, 0);
        assert_eq!(partial.heap_pages, None);
    }

    #[test]
    fn memory_formats_mib_and_kib() {
        assert_eq!(format_heap_pages(32768), "128 МиБ");
        assert_eq!(format_heap_pages(256), "1 МиБ");
        assert_eq!(format_heap_pages(1), "4 КиБ");
        assert_eq!(format_heap_pages(300), "1200 КиБ");
        assert_eq!(format_heap_pages(0), "0 МиБ");
        assert_eq!(format_memory(Some(32768)), "128 МиБ");
        assert_eq!(format_memory(None), "неизвестно");
        let _ = format_heap_pages(u64::MAX);
    }

    #[test]
    fn cpu_uses_russian_pluralization() {
        let cases = [
            (0, "неизвестно"),
            (1, "1 ядро"),
            (2, "2 ядра"),
            (4, "4 ядра"),
            (5, "5 ядер"),
            (11, "11 ядер"),
            (12, "12 ядер"),
            (14, "14 ядер"),
            (21, "21 ядро"),
            (22, "22 ядра"),
            (25, "25 ядер"),
            (101, "101 ядро"),
            (111, "111 ядер"),
        ];
        for (count, expected) in cases {
            assert_eq!(format_cpu(count), expected, "cpus={count}");
        }
    }

    #[test]
    fn network_summary_limits_to_two_and_handles_empty() {
        let empty: [&str; 0] = [];
        assert_eq!(summarize_network(empty), "нет интерфейсов");
        assert_eq!(
            summarize_network(["  "].into_iter()),
            "нет интерфейсов"
        );
        assert_eq!(
            summarize_network([" e1000 10.0.2.15 "]),
            "e1000 10.0.2.15"
        );
        assert_eq!(
            summarize_network(["e1000 10.0.2.15", "lo 127.0.0.1", "third"]),
            "e1000 10.0.2.15; lo 127.0.0.1"
        );
    }

    #[test]
    fn builds_labels_and_fallback_summary() {
        let interfaces = vec!["e1000 10.0.2.15".to_string(), "lo 127.0.0.1".to_string()];
        let snapshot = Snapshot::from_raw(
            "Orbita OS 0.1.0 x86_64-uefi | renderer=software-framebuffer | cpus=4 | heap_pages=32768",
            &interfaces,
            12_345,
        );
        assert_eq!(snapshot.system_label(), "Система · Orbita OS 0.1.0 x86_64-uefi");
        assert_eq!(snapshot.renderer_label(), "Графика · software-framebuffer");
        assert_eq!(snapshot.cpu_label(), "Процессор · 4 ядра");
        assert_eq!(snapshot.memory_label(), "Куча ядра · 128 МиБ");
        assert_eq!(snapshot.network_label(), "Сеть · e1000 10.0.2.15; lo 127.0.0.1");
        assert_eq!(snapshot.uptime_secs, 12);
        let summary = snapshot.fallback_summary();
        assert!(summary.starts_with("about: Orbita OS 0.1.0 x86_64-uefi"));
        assert!(summary.contains("4 ядра"));
        assert!(summary.contains("128 МиБ"));
    }

    #[test]
    fn labels_fall_back_when_kernel_reports_nothing() {
        let snapshot = Snapshot::from_raw("", &[], 0);
        assert_eq!(snapshot.system_label(), "Система · неизвестно");
        assert_eq!(snapshot.renderer_label(), "Графика · неизвестно");
        assert_eq!(snapshot.cpu_label(), "Процессор · неизвестно");
        assert_eq!(snapshot.memory_label(), "Память · неизвестно");
        assert_eq!(snapshot.network_label(), "Сеть · нет интерфейсов");
    }

    #[test]
    fn status_texts_match_contract() {
        assert_eq!(STATUS_INITIAL, "Готово · нажмите «Обновить»");
        assert_eq!(status_refreshed(7), "Обновлено · 7 с");
        assert_eq!(STATUS_SAVED, "Отчёт сохранён · /home/about-info.txt");
        assert_eq!(STATUS_SAVE_FAILED, "Ошибка записи отчёта");
    }

    #[test]
    fn installed_memory_and_heap_are_separate_in_the_report() {
        let snapshot = Snapshot::from_raw("Orbita OS | heap_pages=32768 | ram_kib=524288", &[], 100);
        assert_eq!(snapshot.memory_label(), "Память · 512 МиБ");
        assert!(snapshot.format_report().contains("memory=512 МиБ\nheap_pages=32768"));
        let usable = Snapshot::from_raw("Orbita OS | heap_pages=32768 | usable_kib=347636", &[], 100);
        assert_eq!(usable.memory_label(), "При старте · 339 МиБ");
    }

    #[test]
    fn report_is_key_value_lines() {
        let interfaces = vec!["e1000 10.0.2.15".to_string(), "lo 127.0.0.1".to_string()];
        let snapshot = Snapshot::from_raw(
            "Orbita OS 0.1.0 x86_64-uefi | renderer=software-framebuffer | cpus=4 | heap_pages=32768",
            &interfaces,
            42_900,
        );
        let report = snapshot.format_report();
        assert_eq!(
            report,
            "system=Orbita OS 0.1.0 x86_64-uefi\n\
             renderer=software-framebuffer\n\
             cpus=4\n\
             memory=128 МиБ\n\
             heap_pages=32768\n\
             network=e1000 10.0.2.15; lo 127.0.0.1\n\
             uptime_secs=42\n"
        );
        assert!(report.lines().all(|line| line.contains('=')));
    }

    #[test]
    fn report_flattens_line_breaks_in_values() {
        let snapshot = Snapshot::from_raw("Orbita\nOS | renderer=soft\nware", &[], 1_000);
        let report = snapshot.format_report();
        assert_eq!(report.lines().count(), 7);
        assert!(report.contains("system=Orbita OS\n"));
        assert!(report.contains("renderer=soft ware\n"));
        assert!(report.contains("heap_pages=\n"));
    }

    #[test]
    fn clamp_text_respects_char_and_byte_limits() {
        assert_eq!(clamp_text("коротко", 100, 200), "коротко");

        let long = "Я".repeat(150); // 300 bytes
        let cut = clamp_text(&long, MAX_LABEL_CHARS, MAX_LABEL_BYTES);
        assert!(cut.len() <= MAX_LABEL_BYTES);
        assert_eq!(cut.len(), 200);
        assert_eq!(cut.chars().count(), 100);

        let mixed = format!("{}a", "Я".repeat(99)); // 199 bytes, 100 chars
        assert_eq!(clamp_text(&mixed, MAX_LABEL_CHARS, MAX_LABEL_BYTES), mixed);
        let over = format!("{}a", "Я".repeat(100)); // 201 bytes
        let cut = clamp_text(&over, MAX_LABEL_CHARS, MAX_LABEL_BYTES);
        assert_eq!(cut.len(), 200);
        assert!(cut.is_char_boundary(cut.len()));

        let emoji = "😀😀😀";
        let cut = clamp_text(emoji, 100, 6);
        assert_eq!(cut, "😀");
    }

    #[test]
    fn labels_with_long_kernel_text_stay_bounded() {
        let raw = format!("{} | renderer={} | cpus=1", "Я".repeat(300), "G".repeat(300));
        let snapshot = Snapshot::from_raw(&raw, &[], 0);
        for label in [
            snapshot.system_label(),
            snapshot.renderer_label(),
            snapshot.cpu_label(),
            snapshot.memory_label(),
            snapshot.network_label(),
        ] {
            let clamped = clamp_text(&label, MAX_LABEL_CHARS, MAX_LABEL_BYTES);
            assert!(clamped.len() <= 256);
            assert!(clamped.chars().count() <= MAX_LABEL_CHARS);
        }
    }

    #[test]
    fn actions_are_registered_in_contract_order() {
        assert_eq!(ACTIONS, ["about.refresh", "about.save"]);
    }
}
