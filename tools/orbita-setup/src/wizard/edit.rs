use super::*;
use alloc::string::ToString;
use orbita_fs::provision::{Layout, MIN_DATA_MIB};

impl Wizard {
    pub(crate) fn size(&self) -> Option<u32> {
        let max = Layout::max_data_mib(self.target?.sectors);
        self.data
            .parse()
            .ok()
            .filter(|n| (MIN_DATA_MIB..=max).contains(n))
    }
    pub(super) fn adjust(&mut self, larger: bool) {
        let Some(target) = self.target else { return };
        let max = Layout::max_data_mib(target.sectors);
        let now = self.size().unwrap_or(MIN_DATA_MIB);
        let delta = if max >= 2048 {
            256
        } else if max >= 256 {
            32
        } else {
            8
        };
        self.data = if larger {
            (now + delta).min(max)
        } else {
            now.saturating_sub(delta).max(MIN_DATA_MIB)
        }
        .to_string();
        self.focus = Item::Size;
        self.touched = false;
    }
    pub(super) fn ready_owner(&mut self) -> bool {
        if !accounts::accepts_owner(&self.name, "000000", true) {
            self.focus = Item::Name;
            self.hint = Some(Hint::Name);
        } else if !accounts::accepts_owner(&self.name, &self.secrets[0], self.pin) {
            self.focus = Item::Secret;
            self.hint = Some(Hint::Secret);
        } else if !bool::from(self.secrets[0].as_bytes().ct_eq(self.secrets[1].as_bytes())) {
            self.focus = Item::Repeat;
            self.hint = Some(Hint::Mismatch);
        } else {
            return true;
        }
        false
    }
    pub(super) fn zones(&mut self) {
        let text = self.filter.to_ascii_lowercase();
        self.zones = Region::all()
            .filter(|zone| text.is_empty() || zone.name().to_ascii_lowercase().contains(&text))
            .collect();
        self.offset = 0;
        self.focus = Item::Search;
    }
    pub(super) fn edit(&mut self, c: Option<char>) {
        let focus = self.focus;
        let (field, max): (&mut String, usize) = match focus {
            Item::Name => (&mut self.name, 24),
            Item::Digits => (&mut self.code, 4),
            Item::Secret | Item::Repeat => (
                &mut self.secrets[usize::from(focus == Item::Repeat)],
                if self.pin { 12 } else { 128 },
            ),
            Item::Search => (&mut self.filter, 32),
            Item::Size => (&mut self.data, 5),
            _ => return,
        };
        if let Some(c) = c {
            let valid = match focus {
                Item::Digits | Item::Size => c.is_ascii_digit(),
                Item::Name => c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'),
                Item::Search => c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'),
                _ if self.pin => c.is_ascii_digit(),
                _ => c.is_ascii_graphic() || c == ' ',
            };
            if !valid || self.hint == Some(Hint::TooLong) {
                return;
            }
            if focus == Item::Size && !self.touched {
                field.clear()
            }
            if field.len() >= max {
                // Do not allow a too-long code or a truncated secret to
                // become valid simply by changing focus.
                field.zeroize();
                self.hint = Some(Hint::TooLong);
                return;
            }
            field.push(c)
        } else {
            field.pop();
        }
        self.hint = None;
        self.touched = true;
        if focus == Item::Search {
            self.zones()
        }
    }
}
