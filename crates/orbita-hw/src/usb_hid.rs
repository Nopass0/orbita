//! USB HID keyboards, relative mice, absolute pens and volume controls.

pub mod mouse;
pub mod receiver;

/// Size of the fixed boot-keyboard input report prefix, in bytes.
pub const BOOT_KEYBOARD_REPORT_LEN: usize = 8;
const SLOTS: usize = 6;
const MAX_TRANSITIONS: usize = 2 * SLOTS + 8;

/// A non-modifier physical key on the Keyboard/Keypad usage page (0x07).
///
/// This is a raw HID usage, not a character, scan code, or layout decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyboardUsage(u8);

impl KeyboardUsage {
    /// Construct an assigned non-modifier usage from its numeric ID.
    ///
    /// Returns `None` for empty slots, error statuses, modifiers, and reserved
    /// IDs in the USB-IF HID Usage Tables 1.7 Keyboard/Keypad page.
    pub const fn from_id(id: u8) -> Option<Self> {
        match id {
            0x04..=0xa4 | 0xb0..=0xdd => Some(Self(id)),
            _ => None,
        }
    }

    /// Return this key's HID usage ID (on page 0x07).
    pub const fn id(self) -> u8 {
        self.0
    }
}

/// A physical modifier identified by its position in the report's bitmap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Modifier {
    /// Left Control (usage 0xe0).
    LeftControl,
    /// Left Shift (usage 0xe1).
    LeftShift,
    /// Left Alt (usage 0xe2).
    LeftAlt,
    /// Left GUI/Super (usage 0xe3).
    LeftGui,
    /// Right Control (usage 0xe4).
    RightControl,
    /// Right Shift (usage 0xe5).
    RightShift,
    /// Right Alt (usage 0xe6).
    RightAlt,
    /// Right GUI/Super (usage 0xe7).
    RightGui,
}

impl Modifier {
    const ORDER: [Self; 8] = [
        Self::LeftControl,
        Self::LeftShift,
        Self::LeftAlt,
        Self::LeftGui,
        Self::RightControl,
        Self::RightShift,
        Self::RightAlt,
        Self::RightGui,
    ];

    /// Return its bit mask in byte 0 of the input report.
    pub const fn mask(self) -> u8 {
        1 << self as u8
    }
}

/// A transition in a physical key or modifier, with no text conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    /// A non-modifier became held.
    KeyPressed(KeyboardUsage),
    /// A non-modifier stopped being held.
    KeyReleased(KeyboardUsage),
    /// A modifier became held.
    ModifierPressed(Modifier),
    /// A modifier stopped being held.
    ModifierReleased(Modifier),
}

/// A bounded, allocation-free batch of key transitions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transitions {
    items: [Transition; MAX_TRANSITIONS],
    len: usize,
}

impl Transitions {
    const fn new() -> Self {
        Self {
            items: [Transition::ModifierReleased(Modifier::LeftControl); MAX_TRANSITIONS],
            len: 0,
        }
    }

    fn push(&mut self, item: Transition) {
        self.items[self.len] = item;
        self.len += 1;
    }

    /// Return the ordered edges for this report, excluding unused entries.
    pub fn as_slice(&self) -> &[Transition] {
        &self.items[..self.len]
    }
}

/// Outcome of a structurally valid boot-keyboard report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReportUpdate {
    /// A complete state snapshot, possibly unchanged.
    Normal(Transitions),
    /// All six key slots are ErrorRollOver. Only modifier changes are known.
    Rollover(Transitions),
}

impl ReportUpdate {
    /// Return the edges that may be dispatched for this update.
    pub fn transitions(&self) -> &[Transition] {
        match self {
            Self::Normal(batch) | Self::Rollover(batch) => batch.as_slice(),
        }
    }
}

/// Error values reported by the Keyboard/Keypad usage page, not actual keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardStatus {
    /// ErrorRollOver in only some slots is not a valid rollover snapshot.
    PartialRollover,
    /// Keyboard POSTFail.
    PostFail,
    /// Keyboard ErrorUndefined.
    Undefined,
}

/// A discarded report. Decoder state is unchanged in all error cases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportError {
    /// Fewer than eight bytes of boot-keyboard input were received.
    Truncated {
        /// Actual length of the supplied packet.
        len: usize,
    },
    /// An invalid key slot carried a keyboard status value.
    KeyboardStatus {
        /// Slot index, 0–5.
        slot: usize,
        /// Reason this slot is not a key.
        status: KeyboardStatus,
    },
    /// A modifier or reserved usage appeared in the non-modifier array.
    InvalidUsage {
        /// Slot index, 0–5.
        slot: usize,
        /// Raw usage ID from the invalid slot.
        id: u8,
    },
}

/// Diff successive boot-keyboard snapshots for one physical device.
///
/// Maintain one decoder per interface. Use [`Self::reset`] when transport
/// disconnects or abandons polling so all previously held keys are released.
#[derive(Default)]
pub struct BootKeyboard {
    modifiers: u8,
    keys: [u8; SLOTS],
}

impl BootKeyboard {
    /// Decode a USB HID boot-keyboard input packet and update this interface.
    ///
    /// The first eight bytes are required; byte 1 and any trailing extension
    /// bytes are ignored. Duplicates and slot order do not generate extra edges.
    /// Ordinary releases precede modifier edges; ordinary presses follow them.
    /// Standard rollover retains the prior ordinary-key set while still tracking
    /// modifiers. Other invalid packets return an error without any changes.
    ///
    /// ```
    /// use orbita_hw::usb_hid::{BootKeyboard, KeyboardUsage, Transition};
    /// let mut keyboard = BootKeyboard::default();
    /// let update = keyboard.update(&[0, 0, 4, 0, 0, 0, 0, 0]).unwrap();
    /// assert_eq!(update.transitions(), &[Transition::KeyPressed(KeyboardUsage::from_id(4).unwrap())]);
    /// assert_eq!(keyboard.reset().as_slice(), &[Transition::KeyReleased(KeyboardUsage::from_id(4).unwrap())]);
    /// ```
    pub fn update(&mut self, bytes: &[u8]) -> Result<ReportUpdate, ReportError> {
        let Some(report) = bytes.first_chunk::<BOOT_KEYBOARD_REPORT_LEN>() else {
            return Err(ReportError::Truncated { len: bytes.len() });
        };
        let slots = &report[2..];
        if slots.iter().all(|&id| id == 0x01) {
            return Ok(ReportUpdate::Rollover(self.replace(report[0], self.keys)));
        }
        let mut keys = [0; SLOTS];
        let mut count = 0;
        for (slot, &id) in slots.iter().enumerate() {
            let status = match id {
                0 => continue,
                1 => KeyboardStatus::PartialRollover,
                2 => KeyboardStatus::PostFail,
                3 => KeyboardStatus::Undefined,
                _ => {
                    if KeyboardUsage::from_id(id).is_none() {
                        return Err(ReportError::InvalidUsage { slot, id });
                    }
                    if !keys.contains(&id) {
                        keys[count] = id;
                        count += 1;
                    }
                    continue;
                }
            };
            return Err(ReportError::KeyboardStatus { slot, status });
        }
        keys.sort_unstable();
        Ok(ReportUpdate::Normal(self.replace(report[0], keys)))
    }

    /// Release every tracked key and modifier and reset to an empty snapshot.
    ///
    /// Call after a disconnect or timeout policy, not for every bad packet.
    pub fn reset(&mut self) -> Transitions {
        self.replace(0, [0; SLOTS])
    }

    fn replace(&mut self, modifiers: u8, keys: [u8; SLOTS]) -> Transitions {
        let mut batch = Transitions::new();
        for id in self.keys {
            if id != 0 && !keys.contains(&id) {
                batch.push(Transition::KeyReleased(KeyboardUsage(id)));
            }
        }
        let flipped = self.modifiers ^ modifiers;
        for modifier in Modifier::ORDER {
            let bit = modifier.mask();
            if flipped & bit != 0 {
                batch.push(if modifiers & bit == 0 {
                    Transition::ModifierReleased(modifier)
                } else {
                    Transition::ModifierPressed(modifier)
                });
            }
        }
        for id in keys {
            if id != 0 && !self.keys.contains(&id) {
                batch.push(Transition::KeyPressed(KeyboardUsage(id)));
            }
        }
        self.modifiers = modifiers;
        self.keys = keys;
        batch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: [u8; 8] = [0; 8];

    fn usage(id: u8) -> KeyboardUsage {
        KeyboardUsage::from_id(id).unwrap()
    }

    #[test]
    fn edges_are_typed_ordered_and_idempotent_for_the_same_snapshot() {
        let mut decoder = BootKeyboard::default();
        let first = [0x02, 0, 6, 4, 0, 4, 0, 0];
        let update = decoder.update(&first).unwrap();
        assert_eq!(
            update.transitions(),
            &[
                Transition::ModifierPressed(Modifier::LeftShift),
                Transition::KeyPressed(usage(4)),
                Transition::KeyPressed(usage(6)),
            ]
        );
        assert!(
            decoder
                .update(&[0x02, 9, 4, 6, 6, 0, 0, 0, 0xff])
                .unwrap()
                .transitions()
                .is_empty()
        );
        assert_eq!(
            decoder
                .update(&[0x40, 0, 5, 4, 0, 0, 0, 0])
                .unwrap()
                .transitions(),
            &[
                Transition::KeyReleased(usage(6)),
                Transition::ModifierReleased(Modifier::LeftShift),
                Transition::ModifierPressed(Modifier::RightAlt),
                Transition::KeyPressed(usage(5)),
            ]
        );
        assert_eq!(
            decoder.update(&EMPTY).unwrap().transitions(),
            &[
                Transition::KeyReleased(usage(4)),
                Transition::KeyReleased(usage(5)),
                Transition::ModifierReleased(Modifier::RightAlt),
            ]
        );
        assert!(decoder.update(&EMPTY).unwrap().transitions().is_empty());
    }

    #[test]
    fn rollover_only_updates_modifiers_and_recovers_without_fake_key_edges() {
        let mut decoder = BootKeyboard::default();
        decoder.update(&[1, 0, 0x4f, 0, 0, 0, 0, 0]).unwrap();
        let update = decoder.update(&[0x10, 9, 1, 1, 1, 1, 1, 1]).unwrap();
        assert!(matches!(update, ReportUpdate::Rollover(_)));
        assert_eq!(
            update.transitions(),
            &[
                Transition::ModifierReleased(Modifier::LeftControl),
                Transition::ModifierPressed(Modifier::RightControl),
            ]
        );
        assert!(
            decoder
                .update(&[0x10, 0, 0x4f, 0, 0, 0, 0, 0])
                .unwrap()
                .transitions()
                .is_empty()
        );
        assert_eq!(
            decoder.update(&EMPTY).unwrap().transitions(),
            &[
                Transition::KeyReleased(usage(0x4f)),
                Transition::ModifierReleased(Modifier::RightControl),
            ]
        );
    }

    #[test]
    fn malformed_snapshots_are_atomic_even_after_some_valid_slots() {
        let mut decoder = BootKeyboard::default();
        let stable = [0x80, 0, 4, 5, 0, 0, 0, 0];
        decoder.update(&stable).unwrap();
        for len in 0..8 {
            assert_eq!(
                decoder.update(&[0xff; 8][..len]),
                Err(ReportError::Truncated { len })
            );
        }
        for (id, status) in [
            (1, KeyboardStatus::PartialRollover),
            (2, KeyboardStatus::PostFail),
            (3, KeyboardStatus::Undefined),
        ] {
            assert_eq!(
                decoder.update(&[0, 0, 7, id, 0, 0, 0, 0]),
                Err(ReportError::KeyboardStatus { slot: 1, status })
            );
        }
        for id in [0xa5, 0xaf, 0xde, 0xe0, 0xe7, 0xff] {
            assert_eq!(
                decoder.update(&[0, 0, 9, 0, 0, 0, id, 0]),
                Err(ReportError::InvalidUsage { slot: 4, id })
            );
        }
        assert!(decoder.update(&stable).unwrap().transitions().is_empty());
        assert_eq!(
            decoder.reset().as_slice(),
            &[
                Transition::KeyReleased(usage(4)),
                Transition::KeyReleased(usage(5)),
                Transition::ModifierReleased(Modifier::RightGui),
            ]
        );
        assert!(decoder.reset().as_slice().is_empty());
    }

    #[test]
    fn exactly_twenty_edges_fit_when_all_keys_and_modifiers_change() {
        let mut decoder = BootKeyboard::default();
        decoder.update(&[0xff, 0, 4, 5, 6, 7, 8, 9]).unwrap();
        let output = decoder
            .update(&[0, 0, 10, 11, 12, 0xa4, 0xb0, 0xdd])
            .unwrap();
        let edges = output.transitions();
        assert_eq!(edges.len(), 20);
        assert_eq!(edges[0], Transition::KeyReleased(usage(4)));
        assert_eq!(
            edges[6],
            Transition::ModifierReleased(Modifier::LeftControl)
        );
        assert_eq!(edges[13], Transition::ModifierReleased(Modifier::RightGui));
        assert_eq!(edges[19], Transition::KeyPressed(usage(0xdd)));
        assert_eq!(decoder.reset().as_slice().len(), 6);
    }
}
