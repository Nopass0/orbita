//! Window-local web storage. The native page's final HTTP(S) origin is
//! chosen before sending any data into QuickJS. A reply can specify only
//! a store, a key and a value. It cannot name another origin or a file.
use super::Fault;
use alloc::{string::String, sync::Arc, vec::Vec};
use orbita_web::Address;
use serde_json::Value;
use spin::Mutex;

const ORIGINS: usize = 8;
const ENTRIES: usize = 64;
const KEY_BYTES: usize = 256;
const QUOTA: usize = 8192;

type Table = Vec<(String, String)>;
type Snapshot = (Table, Table, String);

pub(super) struct Edit {
    session: bool,
    key: Option<String>,
    value: Option<String>,
}

pub(super) fn decode(value: &Value) -> Result<Vec<Edit>, Fault> {
    let rows = value
        .as_array()
        .filter(|a| a.len() <= ENTRIES)
        .ok_or(Fault::Message)?;
    let mut writes = Vec::with_capacity(rows.len());
    let mut remaining = 2 * QUOTA;
    let mut text = |v: &Value, limit: usize| -> Result<Option<String>, Fault> {
        if v.is_null() {
            return Ok(None);
        }
        let s = v
            .as_str()
            .filter(|s| s.len() <= limit)
            .ok_or(Fault::Message)?;
        remaining = remaining.checked_sub(s.len()).ok_or(Fault::Message)?;
        Ok(Some(s.into()))
    };
    for row in rows {
        let [area, key, value] = row.as_array().ok_or(Fault::Message)?.as_slice() else {
            return Err(Fault::Message);
        };
        let session = match area.as_u64() {
            Some(0) => false,
            Some(1) => true,
            _ => return Err(Fault::Message),
        };
        let key = text(key, KEY_BYTES)?;
        let value = text(value, QUOTA)?;
        if key.is_none() && value.is_some() {
            return Err(Fault::Message);
        }
        writes.push(Edit {
            session,
            key,
            value,
        });
    }
    Ok(writes)
}

#[derive(Default)]
struct Origins {
    clock: u64,
    records: Vec<(String, u64, Table)>,
}

impl Origins {
    fn revision(&self, origin: &str) -> u64 {
        self.records
            .iter()
            .find(|(name, _, _)| name == origin)
            .map_or(0, |(_, ver, _)| *ver)
    }

    fn read(&self, origin: &str) -> Table {
        self.records
            .iter()
            .find(|(name, _, _)| name == origin)
            .map(|(_, _, v)| v.clone())
            .unwrap_or_default()
    }

    fn store(&mut self, origin: &str, table: Table) -> u64 {
        if let Some(i) = self.records.iter().position(|(name, _, _)| name == origin) {
            if self.records[i].2 == table {
                return self.records[i].1;
            }
            self.records.remove(i);
        }
        if table.is_empty() {
            return 0;
        }
        if self.records.len() >= ORIGINS {
            self.records.remove(0);
        }
        self.clock = self.clock.wrapping_add(1).max(1);
        self.records.push((origin.into(), self.clock, table));
        self.clock
    }
}

#[derive(Default)]
pub(in crate::apps::browser) struct Stores {
    window: Arc<Mutex<Origins>>,
    session: Origins,
    origin: Option<String>,
    seen: u64,
    cleared: bool,
    disabled: bool,
}

impl Stores {
    /// An embedded page has no storage authority unless explicitly enabled.
    pub fn isolated(enabled: bool) -> Self {
        Self {
            disabled: !enabled,
            ..Self::default()
        }
    }

    pub fn share_window(&mut self, other: &Self) {
        self.window = other.window.clone();
    }

    /// Visit one current document, under the storage lock only for a small
    /// metadata copy. The inspector cannot enumerate origins, set an origin,
    /// refresh a worker snapshot, or read a revoked/disabled store.
    pub(in crate::apps::browser) fn inspect<R>(
        &self,
        current: &str,
        session: bool,
        visit: impl FnOnce(&str, u64, &[(String, String)]) -> R,
    ) -> Option<R> {
        if self.disabled || self.cleared {
            return None;
        }
        let origin = self.origin.as_deref()?;
        if Address::parse(current)?.resolve("/")?.into_string() != origin {
            return None;
        }
        let read = |stores: &Origins| {
            let entry = stores.records.iter().find(|(name, _, _)| name == origin);
            match entry {
                Some((_, revision, rows)) => visit(origin, *revision, rows),
                None => visit(origin, 0, &[]),
            }
        };
        Some(if session {
            read(&self.session)
        } else {
            read(&self.window.lock())
        })
    }

    pub fn clear(&mut self) {
        self.window.lock().records.clear();
        self.session.records.clear();
        // A worker may still be producing a packet from before Clear.
        self.cleared = true;
    }

    pub(super) fn open(&mut self, url: &str) -> Option<Snapshot> {
        if self.disabled {
            return None;
        }
        self.origin = Address::parse(url)
            .and_then(|address| address.resolve("/"))
            .map(Address::into_string);
        self.cleared = self.origin.is_some();
        self.refresh()
    }

    pub(super) fn refresh(&mut self) -> Option<Snapshot> {
        let origin = self.origin.as_ref()?;
        let store = self.window.lock();
        let revision = store.revision(origin);
        if !self.cleared && revision == self.seen {
            return None;
        }
        self.cleared = false;
        self.seen = revision;
        Some((
            store.read(origin),
            self.session.read(origin),
            origin.clone(),
        ))
    }

    pub(super) fn apply(&mut self, edits: Vec<Edit>) -> Result<(), Fault> {
        if edits.is_empty() || self.cleared {
            return Ok(());
        }
        let name = self.origin.as_ref().ok_or(Fault::Message)?;
        let mut window = self.window.lock();
        let current = window.revision(name);
        let mut local = window.read(name);
        let mut session = self.session.read(name);
        for edit in edits {
            let table = if edit.session {
                &mut session
            } else {
                &mut local
            };
            let Some(key) = edit.key else {
                table.clear();
                continue;
            };
            let index = table.iter().position(|(k, _)| *k == key);
            match (index, edit.value) {
                (Some(i), Some(value)) => table[i].1 = value,
                (Some(i), None) => {
                    table.remove(i);
                }
                (None, Some(value)) => table.push((key, value)),
                (None, None) => {}
            }
            if table.len() > ENTRIES
                || table.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() > QUOTA
            {
                return Err(Fault::Capacity);
            }
        }
        // Both tables are valid. Publish only now. A concurrent update
        // from another tab must still be delivered on our next cycle.
        self.session.store(name, session);
        let revision = window.store(name, local);
        if current == self.seen {
            self.seen = revision;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inspection_honours_the_final_origin_isolation_and_revocation() {
        let mut first = Stores::default();
        let mut second = Stores::default();
        let url = "https://page.example/a";
        first.open(url).unwrap();
        second.share_window(&first);
        second.open(url).unwrap();
        first
            .apply(decode(&json!([[0, "theme", "cloud"], [1, "step", "2"]])).unwrap())
            .unwrap();
        let len = |stores: &Stores, url: &str, session| {
            stores.inspect(url, session, |_, _, rows| rows.len())
        };
        assert_eq!(len(&first, "https://page.example/b", false), Some(1));
        assert_eq!(len(&second, url, false), Some(1));
        assert_eq!(len(&first, url, true), Some(1));
        assert_eq!(len(&second, url, true), Some(0));
        for other in [
            "http://page.example",
            "https://page.example:8443",
            "https://sub.page.example",
            "about:blank",
        ] {
            assert_eq!(len(&first, other, false), None);
        }
        assert_eq!(len(&Stores::isolated(false), url, false), None);
        assert_eq!(len(&Stores::default(), url, false), None);
        first.clear();
        assert_eq!(len(&first, url, true), None);
        assert_eq!(len(&second, url, false), Some(0));
    }

    #[test]
    fn storage_authority_never_comes_from_a_message_or_a_previous_address() {
        let mut stores = Stores::default();
        let home = "https://a.example:443/private?key=secret";
        assert_eq!(stores.open(home).unwrap().2, "https://a.example/");
        stores
            .apply(decode(&json!([[0, "tone", "night"], [1, "mode", "advanced"]])).unwrap())
            .unwrap();
        for invalid in [
            "file:///home/user/index.html",
            "/home/index.html",
            "data:text/html,ok",
            "orbita:home",
            "",
        ] {
            assert!(stores.open(invalid).is_none());
            assert_eq!(
                stores.apply(decode(&json!([[0, "tone", "redirected"]])).unwrap()),
                Err(Fault::Message)
            );
        }
        for other in [
            "http://a.example",
            "https://a.example:8443",
            "https://b.example",
        ] {
            let snapshot = stores.open(other).unwrap();
            assert!(snapshot.0.is_empty() && snapshot.1.is_empty());
        }
        let same = stores.open("https://a.example/account").unwrap();
        assert_eq!(same.0[0].1, "night");
        assert_eq!(same.1[0].1, "advanced");
        for bad in [
            json!([[2, "a", "b"]]),
            json!([[0, null, 42]]),
            json!([[1, null, "x"]]),
            json!([[0, "key", "value", "other.example"]]),
            json!([[0, "k".repeat(KEY_BYTES + 1), "x"]]),
        ] {
            assert!(decode(&bad).is_err());
        }
    }

    #[test]
    fn both_quotas_are_checked_atomically_and_clearing_revokes_pending_changes() {
        let mut a = Stores::default();
        let mut b = Stores::default();
        b.share_window(&a);
        let url = "https://a.example/";
        a.open(url);
        b.open(url);
        let overflow = decode(&json!([
            [0, "first", "yes"],
            [1, "over", "x".repeat(QUOTA)]
        ]))
        .unwrap();
        assert_eq!(a.apply(overflow), Err(Fault::Capacity));
        assert!(a.open(url).unwrap().0.is_empty());
        a.apply(decode(&json!([[0, "one", "1"], [1, "temporary", "tab-a"]])).unwrap())
            .unwrap();
        b.apply(decode(&json!([[0, "two", "2"]])).unwrap()).unwrap();
        let merged = b.refresh().unwrap();
        assert_eq!(merged.0.len(), 2);
        assert!(merged.1.is_empty());
        assert_eq!(a.refresh().unwrap().1[0].1, "tab-a");
        a.clear();
        a.apply(decode(&json!([[0, "stale", "yes"]])).unwrap())
            .unwrap();
        assert!(a.refresh().unwrap().1.is_empty());
        assert!(b.refresh().unwrap().0.is_empty());
        for i in 0..24 {
            a.open(&alloc::format!("https://{i}.example/"));
            a.apply(decode(&json!([[0, "k", "v"], [1, "s", "v"]])).unwrap())
                .unwrap();
        }
        assert_eq!(a.window.lock().records.len(), ORIGINS);
        assert_eq!(a.session.records.len(), ORIGINS);
    }
}
