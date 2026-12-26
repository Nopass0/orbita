//! Keep a few confirmed configurations for different sets of connected
//! screens. Serialized data contains requests, never device capabilities.
use super::*;
const MAGIC: &[u8; 8] = b"ORBDISP1";
const ROW: usize = 30;
const LIMIT: usize = 6;
/// Upper bound for a profile, checked before reading the file.
pub const PROFILE_LIMIT: usize = MAGIC.len() + LIMIT * (2 + MAX_HEADS * ROW) + 4;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    id: u8,
    driver: Driver,
    native: ModeInfo,
    serial: u64,
}
impl From<&Sink> for Key {
    fn from(s: &Sink) -> Self {
        Self {
            id: s.id,
            driver: s.driver,
            native: s.native,
            serial: s.serial,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Record {
    keys: Vec<Key>,
    layout: Layout,
}

impl Record {
    fn matches(&self, sinks: &[Sink]) -> bool {
        self.keys.len() == sinks.len() && sinks.iter().all(|s| self.keys.contains(&Key::from(s)))
    }
}

/// Last six confirmed desktop configurations, matched by connector,
/// driver, EDID identity, preferred mode and refresh, regardless of order.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    records: Vec<Record>,
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &v in bytes {
        crc ^= u32::from(v);
        for _ in 0..8 {
            crc = (crc >> 1) ^ ((0u32.wrapping_sub(crc & 1)) & 0xedb88320);
        }
    }
    !crc
}

fn mode(out: &mut Vec<u8>, m: ModeInfo) {
    out.extend_from_slice(&(m.width as u16).to_le_bytes());
    out.extend_from_slice(&(m.height as u16).to_le_bytes());
    out.push(m.refresh_hz);
}
fn get16(row: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([row[at], row[at + 1]])
}
fn get_mode(row: &[u8], at: usize) -> ModeInfo {
    ModeInfo::new(
        get16(row, at).into(),
        get16(row, at + 2).into(),
        row[at + 4],
    )
}

impl Profile {
    /// Restore only configurations valid for the live driver, including its
    /// current mode set, memory budget, and HDR capabilities.
    pub fn restore(&self, sinks: &[Sink]) -> Option<Layout> {
        self.records
            .iter()
            .rev()
            .find(|r| r.matches(sinks) && r.layout.validate(sinks).is_ok())
            .map(|r| r.layout.clone())
    }

    /// Store a layout the user has explicitly kept. Preview and hotplug
    /// states never replace a confirmed configuration.
    pub fn remember(&mut self, sinks: &[Sink], layout: &Layout) -> Result<(), Invalid> {
        layout.validate(sinks)?;
        let keys = layout
            .screens
            .iter()
            .map(|screen| Key::from(sinks.iter().find(|s| s.id == screen.id).unwrap()))
            .collect();
        self.records.retain(|r| !r.matches(sinks));
        if self.records.len() == LIMIT {
            self.records.remove(0);
        }
        self.records.push(Record {
            keys,
            layout: layout.clone(),
        });
        Ok(())
    }

    /// Encode little-endian fields with a trailing CRC-32 for torn writes.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::from(MAGIC.as_slice());
        for r in &self.records {
            out.extend_from_slice(&[r.layout.primary, r.keys.len() as u8]);
            for (key, s) in r.keys.iter().zip(&r.layout.screens) {
                let driver = match key.driver {
                    Driver::Firmware => 0,
                    Driver::Accelerated => 1,
                    Driver::Virtio => 2,
                    Driver::Gop => 3,
                };
                out.extend_from_slice(&[key.id, driver, s.role as u8, u8::from(s.hdr)]);
                out.extend_from_slice(&key.serial.to_le_bytes());
                mode(&mut out, key.native);
                mode(&mut out, s.mode);
                out.extend_from_slice(&[
                    s.scale as u8,
                    (s.rotation / 90) as u8,
                    s.fps,
                    s.aspect as u8,
                ]);
                out.extend_from_slice(&(s.x as u16).to_le_bytes());
                out.extend_from_slice(&(s.y as u16).to_le_bytes());
            }
        }
        out.extend_from_slice(&checksum(&out).to_le_bytes());
        out
    }

    /// Reject truncation, unsupported flags and unknown versions. Validation
    /// against concrete monitors still runs when restoring a record.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if !(MAGIC.len() + 4..=PROFILE_LIMIT).contains(&bytes.len()) {
            return None;
        }
        let (payload, check) = bytes.split_at(bytes.len() - 4);
        if checksum(payload).to_le_bytes() != check {
            return None;
        }
        let mut data = payload.strip_prefix(MAGIC)?;
        let mut records = Vec::new();
        while !data.is_empty() {
            let primary = *data.first()?;
            let count = usize::from(*data.get(1)?);
            if !(1..=MAX_HEADS).contains(&count) || records.len() == LIMIT {
                return None;
            }
            let mut keys = Vec::new();
            let mut screens = Vec::new();
            for row in data.get(2..2 + count * ROW)?.chunks_exact(ROW) {
                let id = row[0];
                if row[3] > 1 || row[23] > 3 || id >= 16 {
                    return None;
                }
                let driver = match row[1] {
                    0 => Driver::Firmware,
                    1 => Driver::Accelerated,
                    2 => Driver::Virtio,
                    3 => Driver::Gop,
                    _ => return None,
                };
                let aspect = Aspect::from_id(row[25])?;
                if aspect != Aspect::Native && driver != Driver::Gop {
                    return None;
                }
                let role = match row[2] {
                    0 => Role::Extend,
                    1 => Role::Mirror,
                    2 => Role::Off,
                    _ => return None,
                };
                keys.push(Key {
                    id,
                    driver,
                    serial: u64::from_le_bytes(row[4..12].try_into().ok()?),
                    native: get_mode(row, 12),
                });
                screens.push(Screen {
                    id,
                    role,
                    hdr: row[3] == 1,
                    mode: get_mode(row, 17),
                    scale: row[22].into(),
                    rotation: u16::from(row[23]) * 90,
                    fps: row[24],
                    aspect,
                    x: get16(row, 26).into(),
                    y: get16(row, 28).into(),
                });
            }
            records.push(Record {
                keys,
                layout: Layout { primary, screens },
            });
            data = &data[2 + count * ROW..];
        }
        Some(Self { records })
    }
}
