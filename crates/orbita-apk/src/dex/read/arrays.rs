//! D8's static final String[] and double[] literals. Accept only constants
//! and complete single-assignment arrays. No class initializer can become a
//! callable method or touch any guest state.
use super::*;
mod doubles;

#[derive(Clone, Copy)]
enum Constant {
    Number(usize),
    Label(u16),
    Array,
}

pub(super) fn decode(
    words: &[u8],
    registers: usize,
    types: &[&str],
    strings: &[String],
    fields: &mut [Field],
    pool: &mut Vec<Vec<i64>>,
) -> Result<Vec<Vec<u16>>> {
    if words.len() % 2 != 0 || registers > MAX_REGISTERS {
        return Err(Bad);
    }
    let mut arrays = Vec::new();
    let mut doubles = doubles::Decoder::new(pool);
    let mut pending: Vec<Option<u16>> = Vec::new();
    let mut regs = [None; MAX_REGISTERS];
    let bytes = File(words);
    let mut at = 0;
    while at < words.len() {
        let next = |at: &mut usize| {
            let value = bytes.u16(*at)?;
            *at += 2;
            Ok::<_, Error>(value)
        };
        let reg = |index: usize| {
            if index < registers {
                Ok(index)
            } else {
                Err(Bad)
            }
        };
        let op = next(&mut at)?;
        let dst = op >> 8;
        match op & 255 {
            0x0e if dst == 0 && pending.is_empty() => {
                doubles.finish(&bytes, at, !arrays.is_empty())?;
                return Ok(arrays);
            }
            0x12 => {
                regs[reg(dst & 15)?] = Some(Constant::Number(
                    usize::try_from((op as i16) >> 12).map_err(|_| Bad)?,
                ))
            }
            0x13 => {
                regs[reg(dst)?] = Some(Constant::Number(
                    usize::try_from(next(&mut at)? as i16).map_err(|_| Bad)?,
                ))
            }
            0x1a => {
                let index = next(&mut at)?;
                let word = strings.get(index).ok_or(Bad)?;
                if !crate::xml::visible(word, 256) || word.contains('\n') {
                    return Err(Error::Limit);
                }
                regs[reg(dst)?] = Some(Constant::Label(index as u16));
            }
            0x23 if pending.is_empty() => {
                let kind = types.get(next(&mut at)?).copied().ok_or(Bad)?;
                let Some(Constant::Number(size)) = regs[reg(dst >> 4)?] else {
                    return Err(Bad);
                };
                if kind == doubles::TYPE {
                    let register = reg(dst & 15)?;
                    doubles.load(&bytes, &mut at, register, size, fields)?;
                    regs[register] = None;
                    continue;
                }
                if kind != STRING_ARRAY || arrays.len() >= 4 {
                    return Err(Error::Framework);
                }
                if !(1..=crate::resources::MAX_NODES).contains(&size) {
                    return Err(Error::Limit);
                }
                pending.resize(size, None);
                regs[reg(dst & 15)?] = Some(Constant::Array);
            }
            0x4d => {
                let pair = next(&mut at)?;
                let (
                    Some(Constant::Label(value)),
                    Some(Constant::Array),
                    Some(Constant::Number(i)),
                ) = (
                    regs[reg(dst)?],
                    regs[reg(pair & 255)?],
                    regs[reg(pair >> 8)?],
                )
                else {
                    return Err(Bad);
                };
                if pending.get_mut(i).ok_or(Bad)?.replace(value).is_some() {
                    return Err(Bad);
                }
            }
            0x69 if !pending.is_empty() && matches!(regs[reg(dst)?], Some(Constant::Array)) => {
                let Some(Field::Strings(slot @ None)) = fields.get_mut(next(&mut at)?) else {
                    return Err(Bad);
                };
                *slot = Some(arrays.len() as u8);
                arrays.push(pending.drain(..).collect::<Option<Vec<_>>>().ok_or(Bad)?);
                regs[dst] = None;
            }
            _ => return Err(Error::Version),
        }
    }
    Err(Bad)
}

#[cfg(test)]
mod tests {
    use super::*;
    // One field containing ["Harbour"]. All register operands are local.
    const DATA: &[u16] = &[
        0x1012, 0x0023, 0, 0x0112, 0x021a, 0, 0x024d, 0x0100, 0x0069, 0, 0x000e,
    ];

    fn sample(words: &[u16], field: Field) -> Result<Vec<Vec<u16>>> {
        let data: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        decode(
            &data,
            3,
            &[STRING_ARRAY],
            &[String::from("Harbour")],
            &mut [field],
            &mut Vec::new(),
        )
    }

    #[test]
    fn static_array_metadata_requires_complete_and_unique_literal_stores() {
        let pending = Field::Strings(None);
        assert_eq!(sample(DATA, pending).unwrap(), [[0]]);
        assert!(sample(DATA, Field::Static(0)).is_err());
        assert!(sample(DATA, Field::Strings(Some(0))).is_err());
        for end in 0..DATA.len() {
            assert!(sample(&DATA[..end], pending).is_err());
        }
        let mut twice = DATA.to_vec();
        twice.splice(8..8, DATA[6..8].iter().copied());
        assert!(sample(&twice, pending).is_err());
        for (pos, value) in [
            (0, 0x2012),
            (0, 0xf012),
            (1, 0x0323),
            (3, 0x1112),
            (4, 0x031a),
            (5, 1),
            (7, 0x0300),
        ] {
            let mut changed = DATA.to_vec();
            changed[pos] = value;
            assert!(sample(&changed, pending).is_err());
        }
    }

    #[test]
    fn class_initialization_cannot_call_methods_branch_or_load_other_objects() {
        for prefix in [0x71, 0x6e, 0x28, 0x22, 0x62, 0x60, 0x0e] {
            let mut changed = DATA.to_vec();
            changed.insert(0, prefix);
            assert!(sample(&changed, Field::Strings(None)).is_err());
        }
    }
}
