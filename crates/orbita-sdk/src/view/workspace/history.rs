//! A per-terminal history shared by the worker and the local prompt. Both
//! sides retain exactly the same indices for reverse-search replies.
use alloc::{collections::VecDeque, format, string::String, vec::Vec};

/// A reverse-search mask has one bit for each retained command.
pub const MAX_COMMANDS: usize = 128;
/// Maximum UTF-8 bytes per history entry.
pub const MAX_COMMAND_BYTES: usize = 4096;

/// Record a trimmed submission. Queries with arguments are not themselves
/// recorded. Clearing is applied in submission order on both sides of IPC.
pub fn record(recent: &mut VecDeque<String>, command: &str) {
    if let Some(args) = command.strip_prefix("history ") {
        if args.trim() == "-c" {
            recent.clear();
        }
        return;
    }
    if command.is_empty()
        || command.len() > MAX_COMMAND_BYTES
        || recent.back().is_some_and(|last| last == command)
    {
        return;
    }
    if recent.len() == MAX_COMMANDS {
        recent.pop_front();
    }
    recent.push_back(String::from(command));
}

/// Format a numbered history, its newest N entries or substring matches.
/// Include complete lines only and leave room for the worker's reply header.
pub fn listing(recent: &VecDeque<String>, args: &str) -> String {
    let (limit, needle) = match args.trim() {
        "-c" => return String::new(),
        "" => (MAX_COMMANDS, ""),
        arg => {
            if let Some(term) = arg
                .strip_prefix("--find ")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                (MAX_COMMANDS, term)
            } else if let Ok(count @ 1..=MAX_COMMANDS) = arg.parse::<usize>() {
                (count, "")
            } else {
                return String::from("history [1..128 | --find text | -c]");
            }
        }
    };
    let mut remaining = super::LIMIT - 32;
    let mut lines = Vec::new();
    for (i, entry) in recent.iter().enumerate().rev().take(limit) {
        if !entry.contains(needle) {
            continue;
        }
        let line = format!("{:3}  {entry}", i + 1);
        if line.len() + 1 > remaining {
            lines.push(String::from("…"));
            break;
        }
        remaining -= line.len() + 1;
        lines.push(line);
    }
    lines.reverse();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_keep_original_indices_and_clear_lasts_until_the_next_entry() {
        let mut h = VecDeque::new();
        for cmd in ["pwd", "echo дом", "ls", "history --find дом", "history 1"] {
            record(&mut h, cmd);
        }
        assert_eq!(listing(&h, "1"), "  3  ls");
        assert_eq!(listing(&h, "--find дом"), "  2  echo дом");
        assert!(listing(&h, "0").starts_with("history ["));
        record(&mut h, "history -c");
        record(&mut h, "cat");
        assert_eq!(listing(&h, ""), "  1  cat");
    }

    #[test]
    fn full_history_fits_the_transport_without_cutting_utf8_or_the_latest_record() {
        let mut h = VecDeque::new();
        for i in 0..MAX_COMMANDS {
            record(&mut h, &format!("{i} {}", "я".repeat(2046)));
        }
        let output = listing(&h, "");
        assert!(output.starts_with("…\n"));
        assert!(output.ends_with(h.back().unwrap()));
        assert!(output.len() + "output\n".len() <= super::super::LIMIT);
    }
}
