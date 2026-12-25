//! A directory belongs to the active home mount. Numbers are canonical
//! modem values, including a possible leading '+'. Neither phone numbers
//! nor names are part of debug output or serial notifications.
use super::*;
use crate::system::SystemPort;
use alloc::{collections::BTreeSet, vec::Vec};
use core::fmt::Write;

const PATH: &str = "/home/user/.orbita-contacts";
const VERSION: &str = "orbita-contacts-v1\n";
const LIMIT: usize = 256;
const MAX_BYTES: usize = 48 * 1024;
pub(super) const NAME_BYTES: usize = 128;

#[derive(PartialEq, Eq, Clone)]
pub(super) struct Person {
    pub number: Number,
    pub name: String,
    pub favorite: bool,
    pub blocked: bool,
}

impl Person {
    pub fn new(number: Number) -> Self {
        Self {
            number,
            name: String::new(),
            favorite: false,
            blocked: false,
        }
    }

    pub fn named(&self) -> bool {
        !self.name.is_empty()
    }

    fn valid(&self) -> bool {
        self.name.trim() == self.name
            && acceptable(&self.name)
            && (self.named() || (self.blocked && !self.favorite))
    }

    pub fn matches(&self, needle: &str) -> bool {
        if needle.is_empty() || self.name.to_lowercase().contains(needle) {
            return true;
        }
        Number::parse(needle).is_some_and(|n| self.number.as_str().contains(n.as_str()))
    }
}

/// Do not allow line separators, bidirectional overrides or invisible names.
/// No case folding or number reinterpretation is used when writing the file.
pub(super) fn acceptable(name: &str) -> bool {
    name.len() <= NAME_BYTES
        && name.chars().count() <= 64
        && !name.chars().any(|c| {
            c.is_control()
                || matches!(c,
                    '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' |
                    '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                )
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Problem {
    Invalid,
    Read,
    Write,
    Changed,
    Duplicate,
    Full,
    Blocked,
}

impl Problem {
    pub fn message(self, l: Language) -> &'static str {
        match self {
            Self::Invalid => l.text("Проверьте формат контактов", "Invalid contact data"),
            Self::Read => l.text("Контакты недоступны", "Cannot read contacts"),
            Self::Write => l.text("Не удалось сохранить контакт", "Cannot save contact"),
            Self::Changed => l.text(
                "Список изменился. Обновите его",
                "Contacts changed. Reload first",
            ),
            Self::Duplicate => l.text("Номер уже сохранён", "Number already saved"),
            Self::Full => l.text("Сохранено 256 номеров", "Limit of 256 numbers reached"),
            Self::Blocked => l.text("Сначала разблокируйте номер", "Unblock the number first"),
        }
    }
}

#[derive(PartialEq, Eq, Default, Clone)]
pub(super) struct Book {
    // A replaced desktop drops its app state. Also tie a pending write to
    // the active home inode, even if both books are currently empty.
    home: Option<u64>,
    people: Vec<Person>,
}

impl Book {
    pub fn read(sys: &mut dyn SystemPort) -> Result<Self, Problem> {
        let mut book = match sys.read_optional(PATH, MAX_BYTES) {
            Ok(Some(raw)) => Self::parse(&raw).ok_or(Problem::Invalid),
            Ok(None) => Ok(Self::default()),
            Err(_) => Err(Problem::Read),
        }?;
        book.home = sys.file_stamp("/home/user").map(|(inode, _)| inode);
        Ok(book)
    }

    fn parse(raw: &[u8]) -> Option<Self> {
        if raw.len() > MAX_BYTES || !raw.ends_with(b"\n") {
            return None;
        }
        let rows = core::str::from_utf8(raw).ok()?.strip_prefix(VERSION)?;
        let mut people = Vec::new();
        let mut seen = BTreeSet::new();
        for row in rows.split_terminator('\n') {
            if people.len() >= LIMIT {
                return None;
            }
            let mut fields = row.split('\t');
            let key = fields.next()?;
            let number = Number::parse(key)?;
            if key != number.as_str() || !seen.insert(key) {
                return None;
            }
            let flag = |s| match s {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            };
            let favorite = flag(fields.next()?)?;
            let blocked = flag(fields.next()?)?;
            let name = fields.next()?.into();
            let person = Person {
                number,
                name,
                favorite,
                blocked,
            };
            if !person.valid() || fields.next().is_some() {
                return None;
            }
            people.push(person);
        }
        Some(Self { people, home: None })
    }

    fn encode(&self) -> String {
        let mut text = String::from(VERSION);
        for row in &self.people {
            let _ = writeln!(
                text,
                "{}\t{}\t{}\t{}",
                row.number.as_str(),
                u8::from(row.favorite),
                u8::from(row.blocked),
                row.name
            );
        }
        text
    }

    pub fn list(&self) -> &[Person] {
        &self.people
    }

    pub fn find(&self, number: Number) -> Option<&Person> {
        self.people.iter().find(|row| row.number == number)
    }

    /// A single user action may affect only the selected number. A block is
    /// an inbound rule on that exact number, independent of the person's name.
    fn replaced(&self, original: Option<Number>, value: Option<Person>) -> Result<Self, Problem> {
        let mut updated = self.clone();
        if let Some(n) = original {
            let pos = self
                .people
                .iter()
                .position(|row| row.number == n)
                .ok_or(Problem::Changed)?;
            let old = &self.people[pos];
            if old.blocked
                && value.as_ref().is_none_or(|p| p.number != n)
                && (value.is_some() || old.named())
            {
                return Err(Problem::Blocked);
            }
            updated.people.remove(pos);
        }
        if let Some(person) = value {
            if !person.valid() {
                return Err(Problem::Invalid);
            }
            if updated.find(person.number).is_some() {
                return Err(Problem::Duplicate);
            }
            if updated.people.len() >= LIMIT {
                return Err(Problem::Full);
            }
            updated.people.push(person);
            updated
                .people
                .sort_by_cached_key(|p| (p.name.to_lowercase(), String::from(p.number.as_str())));
        }
        Ok(updated)
    }

    /// Re-read the literal regular file immediately before the synchronous VFS
    /// write. Do not repair malformed data, follow aliases or lose stale edits.
    pub fn change(
        &mut self,
        sys: &mut dyn SystemPort,
        original: Option<Number>,
        value: Option<Person>,
    ) -> Result<(), Problem> {
        let updated = self.replaced(original, value)?;
        if Self::read(sys)? != *self {
            return Err(Problem::Changed);
        }
        let encoded = updated.encode();
        if encoded.len() > MAX_BYTES {
            return Err(Problem::Full);
        }
        sys.write_file(PATH, encoded.as_bytes())
            .map_err(|_| Problem::Write)?;
        *self = updated;
        Ok(())
    }
}

pub(crate) fn blocked(sys: &mut dyn SystemPort, number: Number) -> bool {
    Book::read(sys).is_ok_and(|book| book.find(number).is_some_and(|p| p.blocked))
}

#[cfg(test)]
mod tests;
