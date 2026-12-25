//! A per-surface permutation of actions explicitly offered by the installed
//! shell layout. Unknown actions, duplicates and incomplete records fail closed.
use super::*;
use crate::gfx::bitmap::crc32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub id: usize,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Layout(pub [Vec<Row>; GROUPS]);

fn group(visible: &[usize], more: &[usize]) -> Vec<Row> {
    let mut rows: Vec<Row> = visible
        .iter()
        .map(|&id| Row { id, enabled: true })
        .collect();
    for &id in more {
        if !visible.contains(&id) {
            rows.push(Row { id, enabled: false });
        }
    }
    rows
}

fn encode(rows: &[Row]) -> impl Iterator<Item = u8> + '_ {
    rows.iter().map(|r| r.id as u8 | (u8::from(r.enabled) << 7))
}

// Preserve explicit arrangements from the previous built-in phone skin.
// Custom HTML retains the strict baseline check: an upgrade never grants a
// capability that is not in the active layout.
fn migrate(group: usize, current: &[Row], baseline: &[u8], saved: &[u8]) -> Option<Vec<Row>> {
    let (previous, expected) = match group {
        CONTROLS => (
            self::group(&[0, 1, 2, 3, 4, 5, 8], &[6, 7]),
            self::group(&[0, 1, 2, 4, 3, 9, 7, 10, 6], &[8]),
        ),
        BUTTONS => (
            self::group(&[0, 1, 2, 5], &[6, 3, 4]),
            self::group(&[0, 6, 3, 5], &[1, 2, 4]),
        ),
        _ => return None,
    };
    if expected != current || !encode(&previous).eq(baseline.iter().copied()) || baseline == saved {
        return None;
    }
    let mut used = 0u128;
    let mut updated = Vec::with_capacity(current.len());
    for &value in saved {
        let id = usize::from(value & 127);
        let bit = 1u128 << id;
        if used & bit != 0 || !previous.iter().any(|r| r.id == id) {
            return None;
        }
        used |= bit;
        if current.iter().any(|r| r.id == id) {
            updated.push(Row {
                id,
                enabled: value & 128 != 0,
            });
        }
    }
    for row in current {
        if used & (1u128 << row.id) == 0 {
            updated.push(Row {
                id: row.id,
                enabled: false,
            });
        }
    }
    Layout::admissible(group, &updated).then_some(updated)
}

impl Layout {
    pub fn new(s: &skin::Skin) -> Self {
        let mut notices = group(&s.notice_options, &[]);
        for row in &mut notices {
            row.enabled = row.id != COMPACT;
        }
        Self([
            group(&s.controls, &s.extra_controls),
            group(&s.phone_buttons, &s.extra_buttons),
            group(&s.levels, &[]),
            group(&s.quick, &s.extra_quick),
            notices,
        ])
    }

    pub fn install(&self, s: &mut skin::Skin) {
        for (group, slot) in [
            (CONTROLS, &mut s.controls),
            (BUTTONS, &mut s.phone_buttons),
            (LEVELS, &mut s.levels),
            (QUICK, &mut s.quick),
        ] {
            slot.clear();
            slot.extend(self.0[group].iter().filter(|r| r.enabled).map(|r| r.id));
        }
    }

    fn admissible(group: usize, rows: &[Row]) -> bool {
        let n = rows.iter().filter(|r| r.enabled).count();
        match group {
            NOTICES => true,
            BUTTONS => n <= 4,
            CONTROLS if rows.iter().any(|r| r.id != AIRPLANE) => {
                rows.iter().any(|r| r.enabled && r.id != AIRPLANE)
            }
            _ => n > 0,
        }
    }

    pub fn toggle(&mut self, group: usize, i: usize) -> bool {
        let rows = &mut self.0[group];
        let Some(row) = rows.get_mut(i) else {
            return false;
        };
        row.enabled = !row.enabled;
        if !Self::admissible(group, rows) {
            rows[i].enabled = !rows[i].enabled;
            return false;
        }
        true
    }

    pub fn set(&mut self, group: usize, values: &[&str]) -> bool {
        let catalog = &self.0[group];
        let mut next = Vec::new();
        for &key in values {
            let Some(id) = registry(group).iter().position(|&s| s == key) else {
                return false;
            };
            if !catalog.iter().any(|r| r.id == id) || next.iter().any(|r: &Row| r.id == id) {
                return false;
            }
            next.push(Row { id, enabled: true });
        }
        for row in catalog {
            if !next.iter().any(|r| r.id == row.id) {
                next.push(Row {
                    id: row.id,
                    enabled: false,
                });
            }
        }
        if !Self::admissible(group, &next) {
            return false;
        }
        if group == NOTICES {
            for row in &mut self.0[group] {
                row.enabled = next.iter().any(|r| r.id == row.id && r.enabled);
            }
        } else {
            self.0[group] = next;
        }
        true
    }

    /// The stored baseline disambiguates changes to the HTML from user edits.
    /// Editing one HTML group invalidates just that group's override on reload.
    pub fn bytes(&self, defaults: &Self) -> Vec<u8> {
        let mut out = Vec::from(b"OCC\x01".as_slice());
        for (rows, default) in self.0.iter().zip(&defaults.0) {
            out.push(rows.len() as u8);
            out.extend(encode(default));
            out.extend(encode(rows));
        }
        out.extend_from_slice(&crc32(&out).to_le_bytes());
        out
    }

    pub fn decode(&self, bytes: &[u8], allowed: &[usize]) -> Option<Self> {
        if bytes.len() > LIMIT || bytes.len() < 8 + GROUPS {
            return None;
        }
        let (payload, checksum) = bytes.split_at(bytes.len() - 4);
        if crc32(payload).to_le_bytes() != checksum {
            return None;
        }
        let mut rest = payload.strip_prefix(b"OCC\x01")?;
        let mut result = self.clone();
        for (group, default) in self.0.iter().enumerate() {
            let (&size, data) = rest.split_first()?;
            let n = size as usize;
            if n > registry(group).len() {
                return None;
            }
            let (baseline, data) = data.split_at_checked(n)?;
            let (saved, data) = data.split_at_checked(n)?;
            rest = data;
            if !allowed.contains(&group) {
                continue;
            }
            if !encode(default).eq(baseline.iter().copied()) {
                if let Some(rows) = migrate(group, default, baseline, saved) {
                    result.0[group] = rows;
                }
                continue;
            }
            let mut rows = Vec::new();
            for &value in saved {
                let id = (value & 127) as usize;
                if !default.iter().any(|r| r.id == id) || rows.iter().any(|r: &Row| r.id == id) {
                    return None;
                }
                rows.push(Row {
                    id,
                    enabled: value & 128 != 0,
                });
            }
            if !Self::admissible(group, &rows)
                || (group == NOTICES && rows.iter().zip(default).any(|(a, b)| a.id != b.id))
            {
                return None;
            }
            result.0[group] = rows;
        }
        rest.is_empty().then_some(result)
    }
}

#[cfg(test)]
mod migration {
    use super::*;

    #[test]
    fn upgrade_keeps_custom_order_and_hides_new_buttons_only_for_custom_profiles() {
        let mut skin = Desktop::new(crate::system::DemoSystem::boxed()).skin;
        let now = Layout::new(&skin);
        let mut old = now.clone();
        old.0[CONTROLS] = group(&[0, 1, 2, 3, 4, 5, 8], &[6, 7]);
        old.0[BUTTONS] = group(&[0, 1, 2, 5], &[6, 3, 4]);
        let read = |s: &Layout| now.decode(&s.bytes(&old), &[CONTROLS, BUTTONS]).unwrap();
        assert_eq!(read(&old), now);
        let mut custom = old.clone();
        custom.0[CONTROLS] = group(&[5, 2, 7], &[0, 1, 3, 4, 6, 8]);
        custom.0[BUTTONS] = group(&[4, 1], &[0, 2, 3, 5, 6]);
        let migrated = read(&custom);
        migrated.install(&mut skin);
        assert_eq!(skin.controls, [2, 7]);
        assert_eq!(skin.phone_buttons, [4, 1]);
        assert_eq!(
            now.decode(&migrated.bytes(&now), &[CONTROLS, BUTTONS]),
            Some(migrated)
        );
        custom.0[CONTROLS][0].id = 10;
        assert_eq!(read(&custom).0[CONTROLS], now.0[CONTROLS]);
        custom.0[CONTROLS][0].id = 2;
        assert_eq!(read(&custom).0[CONTROLS], now.0[CONTROLS]);
    }
}
