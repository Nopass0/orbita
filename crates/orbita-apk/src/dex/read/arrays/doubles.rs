//! D8's static final double[] literals. Decode only the straight-line
//! new-array, fill-array-data, sput-object sequence. The array contents
//! live in the immutable Program and have no write instruction at runtime.
use super::*;

pub(super) const TYPE: &str = "[D";
const SLOTS: usize = 4;
const LENGTH: usize = 64;

/// Slots are allocated from the entire APK's pool. Offsets and field
/// numbers are local to a single class initializer in one DEX.
pub(super) struct Decoder<'a> {
    pool: &'a mut Vec<Vec<i64>>,
    payloads: Vec<(usize, usize)>,
}

impl<'a> Decoder<'a> {
    pub(super) fn new(pool: &'a mut Vec<Vec<i64>>) -> Self {
        Self {
            pool,
            payloads: Vec::new(),
        }
    }

    pub(super) fn load(
        &mut self,
        bytes: &File<'_>,
        at: &mut usize,
        register: usize,
        size: usize,
        fields: &mut [Field],
    ) -> Result<()> {
        if self.pool.len() >= SLOTS || !(1..=LENGTH).contains(&size) {
            return Err(Error::Limit);
        }
        let pc = *at;
        if bytes.u16(pc)? != (register << 8) | 0x26 || bytes.u16(pc + 6)? != (register << 8) | 0x69
        {
            return Err(Bad);
        }
        let field = fields.get_mut(bytes.u16(pc + 8)?).ok_or(Bad)?;
        if *field != Field::Doubles(None) {
            return Err(Bad);
        }
        let offset = bytes.word(pc + 2)?;
        // Positive offset in DEX code units. A payload must be 4-byte
        // aligned and have the same width and count as its declaration.
        if !(5..=i32::MAX as usize).contains(&offset) {
            return Err(Bad);
        }
        let start = pc.checked_add(offset * 2).ok_or(Bad)?;
        if !start.is_multiple_of(4)
            || bytes.u16(start)? != 0x0300
            || bytes.u16(start + 2)? != 8
            || bytes.word(start + 4)? != size
        {
            return Err(Bad);
        }
        let data = bytes.at(start + 8, size * 8)?;
        let values = data
            .chunks_exact(8)
            .map(|word| word.try_into().map(i64::from_le_bytes).map_err(|_| Bad))
            .collect::<Result<Vec<_>>>()?;
        self.payloads.push((start, start + 8 + data.len()));
        *field = Field::Doubles(Some(self.pool.len() as u8));
        self.pool.push(values);
        *at += 10;
        Ok(())
    }

    /// Reject overlapping, aliased, unused or trailing payloads. An odd
    /// instruction count needs exactly one zero nop before the first array.
    pub(super) fn finish(
        mut self,
        bytes: &File<'_>,
        mut at: usize,
        has_strings: bool,
    ) -> Result<()> {
        if self.payloads.is_empty() {
            return (has_strings && at == bytes.0.len())
                .then_some(())
                .ok_or(Bad);
        }
        if !at.is_multiple_of(4) {
            if bytes.u16(at)? != 0 {
                return Err(Bad);
            }
            at += 2;
        }
        self.payloads.sort_unstable();
        for (start, end) in self.payloads {
            if at != start {
                return Err(Bad);
            }
            at = end;
        }
        (at == bytes.0.len()).then_some(()).ok_or(Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // double[] a = { -0.0, 1.25 }; D8 uses the same register for length
    // and the array. There is one nop before the array-data-payload.
    const TWO: &[u16] = &[
        0x2012, 0x0023, 0, 0x0026, 7, 0, 0x0069, 0, 0x000e, 0, 0x0300, 8, 2, 0, 0, 0, 0, 0x8000, 0,
        0, 0, 0x3ff4,
    ];

    fn sample(words: &[u16], field: Field, pool: &mut Vec<Vec<i64>>) -> Result<Field> {
        let data: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let mut fields = [field];
        decode(&data, 1, 0, &[TYPE], &[], &mut fields, pool)?;
        Ok(fields[0])
    }

    #[test]
    fn doubles_are_immutable_bounded_and_keep_their_ieee_bits_across_dex_files() {
        let mut pool = Vec::new();
        for id in 0..SLOTS {
            assert_eq!(
                sample(TWO, Field::Doubles(None), &mut pool),
                Ok(Field::Doubles(Some(id as u8)))
            );
            assert_eq!(pool[id], [i64::MIN, 1.25f64.to_bits() as i64]);
        }
        assert_eq!(
            sample(TWO, Field::Doubles(None), &mut pool),
            Err(Error::Limit)
        );
        for field in [Field::Strings(None), Field::Doubles(Some(0)), Field::Float] {
            assert!(sample(TWO, field, &mut Vec::new()).is_err());
        }
    }

    #[test]
    fn rejects_misaligned_or_overlapping_payloads_and_rewritten_registers() {
        let bad = |words: &[u16]| {
            assert!(sample(words, Field::Doubles(None), &mut Vec::new()).is_err());
        };
        for end in 0..TWO.len() {
            bad(&TWO[..end]);
        }
        for (i, word) in [
            (0, 0x1012),
            (0, 0x0012),
            (1, 0x0123),
            (2, 1),
            (3, 0x0126),
            (4, 3),
            (4, 6),
            (4, 8),
            (5, 0xffff),
            (6, 0x0169),
            (7, 1),
            (8, 0),
            (9, 0x000e),
            (10, 0x0200),
            (11, 4),
            (12, 1),
            (13, 1),
        ] {
            let mut words = TWO.to_vec();
            words[i] = word;
            bad(&words);
        }
        let mut hidden = TWO.to_vec();
        hidden.push(0);
        bad(&hidden);

        // Two fields pointing to one payload. The two stores are otherwise
        // valid and use distinct registers/fields where needed.
        let mut both = TWO[..8].to_vec();
        both.extend_from_slice(TWO);
        both[4] += 8;
        both[15] = 1;
        let bytes: Vec<_> = both.iter().flat_map(|w| w.to_le_bytes()).collect();
        assert!(
            decode(
                &bytes,
                1,
                0,
                &[TYPE],
                &[],
                &mut [Field::Doubles(None); 2],
                &mut Vec::new()
            )
            .is_err()
        );
    }
}
