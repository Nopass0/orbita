//! Native "System Monitor" GUI application for the Orbita desktop.
//!
//! Publishes live system metrics into the markup-defined view and reacts to
//! the three registered actions (refresh, pause/resume, save report).

use orbita_sdk::sys::{net, os, time};
use orbita_sdk::view::{Event, Ui, ViewError};

#[derive(Clone, Copy)]
enum Action {
    Refresh,
    Toggle,
    Save,
}

const ACTIONS: [(&str, Action); 3] = [
    ("monitor.refresh", Action::Refresh),
    ("monitor.toggle", Action::Toggle),
    ("monitor.save", Action::Save),
];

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
    ram: Option<os::Ram>,
}

impl Default for OsInfo {
    fn default() -> Self {
        Self {
            renderer: "неизвестно".to_string(),
            cpus: 0,
            heap_pages: 0,
            ram: None,
        }
    }
}

/// Parse `Orbita OS 0.1.0 x86_64-uefi | renderer=... | cpus=4 | heap_pages=32768`.
fn parse_os_info(raw: &str) -> OsInfo {
    let mut info = OsInfo { ram: os::Ram::from_info(raw), ..OsInfo::default() };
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
        info.capacity(),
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

impl OsInfo {
    fn capacity(&self) -> String {
        match self.ram {
            Some(ram) => format!("{} МиБ", ram.mib()),
            None if self.heap_pages != 0 => format_memory(self.heap_pages),
            None => "неизвестно".to_string(),
        }
    }

    fn memory_label(&self) -> String {
        let title = match self.ram {
            Some(os::Ram::BootUsable(_)) => "При старте",
            None if self.heap_pages != 0 => "Куча ядра",
            _ => "Память",
        };
        format!("{title} · {}", self.capacity())
    }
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

    fn publish(&self, ui: &mut Ui) {
        put(ui, "uptime", &uptime_label(now_secs()));
        put(ui, "cpu", &cpu_label(self.info.cpus));
        put(ui, "renderer", &renderer_label(&self.info.renderer));
        put(ui, "memory", &self.info.memory_label());
        put(ui, "network", &network_label(&self.network));
        put(ui, "updates", &updates_label(self.updates));
    }

    fn fallback_summary(&self) -> String {
        format!(
            "monitor: uptime={}s cpus={} renderer={} memory={} network={} updates={}",
            now_secs(),
            self.info.cpus,
            self.info.renderer,
            self.info.capacity(),
            self.network,
            self.updates,
        )
    }
}

/// Publish one dynamic label, truncated safely to [`MAX_LABEL_BYTES`].
fn put(ui: &mut Ui, id: &str, value: &str) {
    ui.text(id, truncate_label(value));
}

fn run() -> i32 {
    let mut state = State::collect();
    let result = orbita_sdk::window!("Монитор системы")
        .bindings(&ACTIONS)
        .run(|event, ui| {
            match event {
                Event::Mount => state.publish(ui),
                Event::Timer | Event::Action(Action::Refresh) => {
                    state.updates = state.updates.saturating_add(1);
                    state.refresh_metrics();
                    if matches!(event, Event::Action(Action::Refresh)) {
                        state.status = format!("Обновлено вручную · {} с", now_secs());
                    }
                    state.publish(ui);
                }
                Event::Action(Action::Toggle) => {
                    state.paused = !state.paused;
                    state.status = if state.paused { STATUS_PAUSED } else { STATUS_RUNNING }.to_string();
                }
                Event::Action(Action::Save) => {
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
                }
            }
            ui.timer(if state.paused { 0 } else { 1000 });
            put(ui, "status", &state.status);
            put(ui, "key-toggle", toggle_label(state.paused));
        });
    match result {
        Ok(()) => 0,
        Err(ViewError::Unavailable) => {
            println!("{}", state.fallback_summary());
            0
        }
        Err(_) => 1,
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
        assert_eq!(parse_os_info("heap_pages=32768").memory_label(), "Куча ядра · 128 МиБ");
    }

    #[test]
    fn monitor_prefers_installed_memory_and_marks_boot_fallback() {
        let info = parse_os_info("cpus=4 | heap_pages=32768 | ram_kib=524288");
        assert_eq!(info.memory_label(), "Память · 512 МиБ");
        assert!(format_report(&info, "", 0, 0, false).contains("memory=512 МиБ"));
        let info = parse_os_info("heap_pages=32768 | usable_kib=347636");
        assert_eq!(info.memory_label(), "При старте · 339 МиБ");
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
