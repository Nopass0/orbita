//! Native "System Monitor" GUI application for the Orbita desktop.
//!
//! Publishes live system metrics into the markup-defined view and reacts to
//! the three registered actions (refresh, pause/resume, save report).

use orbita_sdk::sys::{net, os, time};
use orbita_sdk::view::{View, WaitEvent};

/// Actions registered with the view; markup may only trigger these.
const ACTIONS: [&str; 3] = ["monitor.refresh", "monitor.toggle", "monitor.save"];

/// Where the manual report is written by the save action.
const REPORT_PATH: &str = "/home/monitor-report.txt";

/// Maximum UTF-8 byte length of a published dynamic label.
const MAX_LABEL_BYTES: usize = 200;

const STATUS_RUNNING: &str = "Обновляется каждую секунду";
const STATUS_PAUSED: &str = "Пауза · нажмите «Старт»";

/// Parsed fields of `os::info()`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OsInfo {
    /// Renderer name reported by the kernel.
    renderer: String,
    /// Number of CPUs.
    cpus: u32,
    /// Heap size in 4 KiB pages.
    heap_pages: u64,
}

impl Default for OsInfo {
    fn default() -> Self {
        Self {
            renderer: "неизвестно".to_string(),
            cpus: 0,
            heap_pages: 0,
        }
    }
}

/// Parse `Orbita OS 0.1.0 x86_64-uefi | renderer=... | cpus=4 | heap_pages=32768`.
fn parse_os_info(raw: &str) -> OsInfo {
    let mut info = OsInfo::default();
    for part in raw.split('|') {
        let part = part.trim();
        if let Some(value) = part.strip_prefix("renderer=") {
            let value = value.trim();
            if !value.is_empty() {
                info.renderer = value.to_string();
            }
        } else if let Some(value) = part.strip_prefix("cpus=") {
            info.cpus = value.trim().parse().unwrap_or(0);
        } else if let Some(value) = part.strip_prefix("heap_pages=") {
            info.heap_pages = value.trim().parse().unwrap_or(0);
        }
    }
    info
}

/// Format heap pages (4 KiB each) as a human-readable size.
fn format_memory(heap_pages: u64) -> String {
    let kib = heap_pages.saturating_mul(4);
    if kib % 1024 == 0 {
        format!("{} МиБ", kib / 1024)
    } else {
        format!("{kib} КиБ")
    }
}

/// Summarize up to two network interfaces, or report none.
fn network_summary(interfaces: &[String]) -> String {
    if interfaces.is_empty() {
        return "нет интерфейсов".to_string();
    }
    interfaces.iter().take(2).cloned().collect::<Vec<_>>().join("; ")
}

/// Label for the toggle button depending on pause state.
fn toggle_label(paused: bool) -> &'static str {
    if paused { "Старт" } else { "Пауза" }
}

/// Trim `text` to at most `MAX_LABEL_BYTES` UTF-8 bytes without splitting a char.
fn truncate_label(text: &str) -> &str {
    if text.len() <= MAX_LABEL_BYTES {
        return text;
    }
    let mut end = 0;
    for (idx, ch) in text.char_indices() {
        let next = idx + ch.len_utf8();
        if next > MAX_LABEL_BYTES {
            break;
        }
        end = next;
    }
    &text[..end]
}

/// Build the `key=value` report written to [`REPORT_PATH`].
fn format_report(info: &OsInfo, network: &str, uptime_secs: u64, updates: u64, paused: bool) -> String {
    format!(
        "uptime={uptime_secs}\ncpus={}\nrenderer={}\nmemory={}\nnetwork={network}\nupdates={updates}\npaused={paused}\n",
        info.cpus,
        info.renderer,
        format_memory(info.heap_pages),
    )
}

fn uptime_label(secs: u64) -> String {
    format!("Время работы · {secs} с")
}

fn cpu_label(cpus: u32) -> String {
    format!("Процессор · {cpus}")
}

fn renderer_label(renderer: &str) -> String {
    format!("Графика · {renderer}")
}

fn memory_label(heap_pages: u64) -> String {
    format!("Память · {}", format_memory(heap_pages))
}

fn network_label(summary: &str) -> String {
    format!("Сеть · {summary}")
}

fn updates_label(count: u64) -> String {
    format!("Обновлений · {count}")
}

fn now_secs() -> u64 {
    time::now_ms() / 1000
}

/// Live state of the monitor.
struct State {
    info: OsInfo,
    network: String,
    updates: u64,
    paused: bool,
    status: String,
}

impl State {
    fn collect() -> Self {
        let info = parse_os_info(&os::info());
        let interfaces: Vec<String> = net::interfaces().into_iter().map(|i| i.summary).collect();
        Self {
            info,
            network: network_summary(&interfaces),
            updates: 0,
            paused: false,
            status: STATUS_RUNNING.to_string(),
        }
    }

    /// Re-read OS and network metrics from the kernel.
    fn refresh_metrics(&mut self) {
        self.info = parse_os_info(&os::info());
        let interfaces: Vec<String> = net::interfaces().into_iter().map(|i| i.summary).collect();
        self.network = network_summary(&interfaces);
    }

    fn publish(&self, view: &View<'_>) {
        let secs = now_secs();
        put(view, "uptime", &uptime_label(secs));
        put(view, "cpu", &cpu_label(self.info.cpus));
        put(view, "renderer", &renderer_label(&self.info.renderer));
        put(view, "memory", &memory_label(self.info.heap_pages));
        put(view, "network", &network_label(&self.network));
        put(view, "updates", &updates_label(self.updates));
        put(view, "status", &self.status);
        put(view, "key-toggle", toggle_label(self.paused));
    }

    fn fallback_summary(&self) -> String {
        format!(
            "monitor: uptime={}s cpus={} renderer={} memory={} network={} updates={}",
            now_secs(),
            self.info.cpus,
            self.info.renderer,
            format_memory(self.info.heap_pages),
            self.network,
            self.updates,
        )
    }
}

/// Publish one dynamic label, truncated safely to [`MAX_LABEL_BYTES`].
fn put(view: &View<'_>, id: &str, value: &str) {
    view.text(id, truncate_label(value));
}

fn run() -> i32 {
    let mut state = State::collect();
    let Some(view) = View::show(
        "Монитор системы",
        include_str!("../ui/layout.html"),
        include_str!("../ui/style.css"),
        &ACTIONS,
        &[],
    ) else {
        println!("{}", state.fallback_summary());
        return 0;
    };
    state.publish(&view);

    loop {
        match view.wait(1000) {
            WaitEvent::Closed => return 0,
            WaitEvent::Idle => {
                if !state.paused {
                    state.updates = state.updates.saturating_add(1);
                    state.refresh_metrics();
                    state.publish(&view);
                }
            }
            WaitEvent::Action("monitor.refresh") => {
                state.updates = state.updates.saturating_add(1);
                state.refresh_metrics();
                state.status = format!("Обновлено вручную · {} с", now_secs());
                state.publish(&view);
            }
            WaitEvent::Action("monitor.toggle") => {
                state.paused = !state.paused;
                state.status = if state.paused {
                    STATUS_PAUSED.to_string()
                } else {
                    STATUS_RUNNING.to_string()
                };
                put(&view, "key-toggle", toggle_label(state.paused));
                put(&view, "status", &state.status);
            }
            WaitEvent::Action("monitor.save") => {
                let report = format_report(
                    &state.info,
                    &state.network,
                    now_secs(),
                    state.updates,
                    state.paused,
                );
                state.status = match std::fs::write(REPORT_PATH, report.as_bytes()) {
                    Ok(()) => format!("Отчёт сохранён · {REPORT_PATH}"),
                    Err(_) => "Ошибка записи отчёта".to_string(),
                };
                put(&view, "status", &state.status);
            }
            WaitEvent::Action(_) => {}
        }
    }
}

fn main() {
    std::process::exit(run());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_os_info_fields() {
        let info = parse_os_info("Orbita OS 0.1.0 x86_64-uefi | renderer=linear-fb | cpus=4 | heap_pages=32768");
        assert_eq!(info.renderer, "linear-fb");
        assert_eq!(info.cpus, 4);
        assert_eq!(info.heap_pages, 32768);
    }

    #[test]
    fn os_info_falls_back_on_garbage() {
        let info = parse_os_info("unexpected");
        assert_eq!(info, OsInfo::default());
        let partial = parse_os_info("renderer= | cpus=x | heap_pages=");
        assert_eq!(partial.renderer, "неизвестно");
        assert_eq!(partial.cpus, 0);
        assert_eq!(partial.heap_pages, 0);
    }

    #[test]
    fn memory_formats_mib_and_kib() {
        assert_eq!(format_memory(32768), "128 МиБ");
        assert_eq!(format_memory(0), "0 МиБ");
        assert_eq!(format_memory(1), "4 КиБ");
        assert_eq!(memory_label(32768), "Память · 128 МиБ");
    }

    #[test]
    fn network_summary_limits_to_two_and_handles_empty() {
        assert_eq!(network_summary(&[]), "нет интерфейсов");
        assert_eq!(
            network_summary(&["e1000 10.0.2.15".into()]),
            "e1000 10.0.2.15"
        );
        assert_eq!(
            network_summary(&["a".into(), "b".into(), "c".into()]),
            "a; b"
        );
        assert_eq!(network_label("нет интерфейсов"), "Сеть · нет интерфейсов");
    }

    #[test]
    fn report_has_expected_keys() {
        let info = parse_os_info("renderer=virtio-gpu | cpus=4 | heap_pages=32768");
        let report = format_report(&info, "e1000 10.0.2.15", 42, 7, true);
        assert_eq!(
            report,
            "uptime=42\ncpus=4\nrenderer=virtio-gpu\nmemory=128 МиБ\nnetwork=e1000 10.0.2.15\nupdates=7\npaused=true\n"
        );
        assert!(report.lines().all(|line| line.contains('=')));
    }

    #[test]
    fn truncate_respects_utf8_byte_limit() {
        let short = "Сеть · ok";
        assert_eq!(truncate_label(short), short);

        let long = "Я".repeat(150); // 300 bytes
        let cut = truncate_label(&long);
        assert!(cut.len() <= MAX_LABEL_BYTES);
        assert_eq!(cut.len(), MAX_LABEL_BYTES); // 200 = 100 * 2 bytes
        assert_eq!(cut.chars().count(), 100);

        let mixed = format!("{}a", "Я".repeat(99)); // 199 bytes + 'a' = 200
        assert_eq!(truncate_label(&mixed), mixed);
        let over = format!("{}a", "Я".repeat(100)); // 201 bytes
        let cut = truncate_label(&over);
        assert_eq!(cut.len(), 200);
        assert!(cut.is_char_boundary(cut.len()));
    }

    #[test]
    fn toggle_label_switches() {
        assert_eq!(toggle_label(false), "Пауза");
        assert_eq!(toggle_label(true), "Старт");
    }

    #[test]
    fn label_formatters_match_contract() {
        assert_eq!(uptime_label(12), "Время работы · 12 с");
        assert_eq!(cpu_label(4), "Процессор · 4");
        assert_eq!(renderer_label("bochs"), "Графика · bochs");
        assert_eq!(updates_label(3), "Обновлений · 3");
    }
}
