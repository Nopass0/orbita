//! DEX wide values occupy two consecutive registers. Keep the slot mask
//! from the type list, never scan a concatenated descriptor for 'J'.
use super::{Error, Result};
use Error::Dex as Bad;

#[derive(Clone, Copy, Default)]
pub(super) struct Widths {
    low: u8,
    bytes: u8,
    ints: u8,
    chars: u8,
    pub result: bool,
}

impl Widths {
    pub fn new(result: &str) -> Self {
        Self {
            result: matches!(result, "J" | "D"),
            ..Self::default()
        }
    }

    pub fn argument(&mut self, slot: u8, ty: &str) -> Result<u8> {
        let words = match ty {
            "V" => return Err(Error::Version),
            "J" | "D" => 2,
            _ => 1,
        };
        let end = slot
            .checked_add(words)
            // The extra word is reserved for the final long in (JJJ)V.
            // The DEX linker additionally restricts it to record constructors.
            .filter(|n| *n <= 5 || (slot == 4 && self.low == 0b0101 && ty == "J" && !self.result))
            .ok_or(Error::Version)?;
        match ty {
            "J" | "D" => self.low |= 1 << slot,
            "[B" => self.bytes |= 1 << slot,
            "[I" => self.ints |= 1 << slot,
            "[C" => self.chars |= 1 << slot,
            _ => {}
        }
        Ok(end)
    }

    pub fn arrays(self, is_static: bool) -> (u8, u8, u8) {
        let receiver = u8::from(!is_static);
        (
            self.bytes << receiver,
            self.ints << receiver,
            self.chars << receiver,
        )
    }

    pub fn pairs(self, is_static: bool) -> u8 {
        self.low << u8::from(!is_static)
    }

    // Format 35c lists both words separately. A split pair cannot be
    // reconstructed from unrelated registers, even when both are numeric.
    pub fn check_words(self, is_static: bool, args: &[u8]) -> Result<()> {
        let mut mask = self.pairs(is_static);
        while mask != 0 {
            let index = mask.trailing_zeros() as usize;
            let pair = args.get(index..index + 2).ok_or(Bad)?;
            if pair[0].checked_add(1) != Some(pair[1]) {
                return Err(Bad);
            }
            mask &= mask - 1;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Long {
    Const(u8, i64),
    Move(u8, u8),
    Neg(u8, u8),
    Not(u8, u8),
    FromInt(u8, u8),
    ToInt(u8, u8),
    Compare(u8, u8, u8),
    // Same arithmetic numbering as int. Only shifts take a narrow RHS.
    Math(u8, u8, u8, u8),
}

impl Long {
    pub(crate) fn checked(self, count: u8) -> Result<Self> {
        let pair = |r: u8| r.checked_add(1).is_some_and(|hi| hi < count);
        let valid = match self {
            Self::Const(dst, _) => pair(dst),
            Self::Move(dst, src) | Self::Neg(dst, src) | Self::Not(dst, src) => {
                pair(dst) && pair(src)
            }
            Self::FromInt(dst, src) => pair(dst) && src < count,
            Self::ToInt(dst, src) => dst < count && pair(src),
            Self::Compare(dst, a, b) => dst < count && pair(a) && pair(b),
            Self::Math(op, dst, a, b) => {
                pair(dst)
                    && pair(a)
                    && match op {
                        0..=7 => pair(b),
                        8..=10 => b < count,
                        _ => false,
                    }
            }
        };
        valid.then_some(self).ok_or(Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitive_array_slots_follow_wide_words_and_receiver() {
        let mut w = Widths::new("V");
        assert_eq!(w.argument(0, "[B"), Ok(1));
        assert_eq!(w.argument(1, "J"), Ok(3));
        assert_eq!(w.argument(3, "[I"), Ok(4));
        assert_eq!(w.argument(4, "[[I"), Ok(5));
        assert_eq!(w.arrays(true), (1, 8, 0));
        assert_eq!(w.arrays(false), (2, 16, 0));
        let mut w = Widths::new("I");
        assert_eq!(w.argument(0, "[C"), Ok(1));
        assert_eq!(w.arrays(false), (0, 0, 2));
    }

    #[test]
    fn only_three_adjacent_longs_may_exceed_five_words() {
        let mut w = Widths::new("V");
        for slot in [0, 2, 4] {
            assert_eq!(w.argument(slot, "J"), Ok(slot + 2));
        }
        assert_eq!(w.pairs(false), 0b0101010);
        assert!(w.check_words(false, &[0, 1, 2, 3, 4, 5, 6]).is_ok());
        assert!(w.check_words(false, &[0, 1, 2, 3, 4, 5, 7]).is_err());
        assert!(w.argument(6, "I").is_err());
    }

    #[test]
    fn only_singular_long_or_double_uses_two_words_and_receiver_precedes_the_mask() {
        let mut doubles = Widths::new("D");
        assert!(doubles.result);
        assert_eq!(doubles.argument(0, "D"), Ok(2));
        assert_eq!(doubles.argument(2, "D"), Ok(4));
        assert_eq!(doubles.pairs(true), 5);
        assert!(doubles.check_words(true, &[6, 7, 3, 4]).is_ok());
        assert!(doubles.check_words(true, &[6, 7, 3, 5]).is_err());
        let mut w = Widths::new("[J");
        assert!(!w.result);
        assert_eq!(w.argument(0, "Ldev/JustJ;"), Ok(1));
        assert_eq!(w.argument(1, "[J"), Ok(2));
        assert_eq!(w.argument(2, "J"), Ok(4));
        assert_eq!(w.pairs(true), 0b0100);
        assert_eq!(w.pairs(false), 0b1000);
        assert!(w.check_words(false, &[3, 4, 5, 1, 2]).is_ok());
        assert!(w.check_words(false, &[3, 4, 5, 2, 1]).is_err());
        assert!(w.check_words(false, &[3, 4, 5, 1]).is_err());
        for ty in ["J", "D", "V"] {
            assert_eq!(w.argument(4, ty), Err(Error::Version));
        }
        assert_eq!(w.argument(4, "I"), Ok(5));
        assert!(w.argument(5, "I").is_err());
    }
}
