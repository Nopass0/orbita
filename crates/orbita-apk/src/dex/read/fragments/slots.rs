//! Instance slots are keyed by the DEX field ID. Names confer no rights.
use super::*;

pub(in crate::dex::read) fn declaration(
    unit: &Tables<'_>,
    owner: usize,
    index: usize,
    access: usize,
) -> Result<FragmentField> {
    let d = &unit.d;
    let field = d.section(80, 8, MAX_FIELDS)?.nth(index).ok_or(Bad)?;
    if d.u16(field)? != owner || !matches!(access, 1 | 2) {
        return Err(Unsupported);
    }
    match unit.class(d.u16(field + 2)?)? {
        STRING => Ok(FragmentField::String),
        "Landroid/view/MenuItem;" => Ok(FragmentField::MenuItem),
        VIEW => Ok(FragmentField::View(None)),
        ty @ (SCROLL | TEXT | BUTTON) => Ok(FragmentField::View(Some(Node::from_class(ty)?))),
        _ => Err(Unsupported),
    }
}

pub(super) fn read(
    unit: &Tables<'_>,
    owner: usize,
    at: &mut usize,
    count: usize,
) -> Result<BTreeMap<u16, FragmentField>> {
    let mut fields = BTreeMap::new();
    let mut index = 0usize;
    for _ in 0..count {
        index = index.checked_add(unit.d.leb(at)?).ok_or(Bad)?;
        let slot = declaration(unit, owner, index, unit.d.leb(at)?)?;
        if fields
            .insert(u16::try_from(index).map_err(|_| Bad)?, slot)
            .is_some()
        {
            return Err(Unsupported);
        }
    }
    Ok(fields)
}

// The sole supported initializer is an APK string literal, written to a
// declared string field on this instance after its verified base constructor.
pub(in crate::dex::read) fn initializers(
    slots: &BTreeMap<u16, FragmentField>,
    receiver: usize,
    ops: &[Op],
) -> Result<()> {
    if !ops.len().is_multiple_of(2) || ops.len() / 2 > slots.len().min(8) {
        return Err(Unsupported);
    }
    let mut written = [None; 8];
    for (i, pair) in ops.chunks_exact(2).enumerate() {
        let [
            Op::Label(src, _),
            Op::Field {
                store: true,
                actor,
                register,
                field,
            },
        ] = pair
        else {
            return Err(Unsupported);
        };
        if usize::from(*actor) != receiver
            || actor == src
            || src != register
            || slots.get(field) != Some(&FragmentField::String)
            || written[..i].contains(&Some(*field))
        {
            return Err(Unsupported);
        }
        written[i] = Some(*field);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_screen_initializer_checks_the_receiver_and_distinct_string_slots() {
        let fields = BTreeMap::from([
            (0, FragmentField::View(None)),
            (1, FragmentField::String),
            (2, FragmentField::String),
        ]);
        let put = |actor, register, field| Op::Field {
            store: true,
            actor,
            register,
            field,
        };
        let label = Op::Label(0, 1);
        let first = put(1, 0, 1);
        let check = |ops: &[Op]| initializers(&fields, 1, ops);
        assert!(check(&[label, first, label, put(1, 0, 2)]).is_ok());
        assert!(check(&[label, first, label, first]).is_err());
        assert!(check(&[label]).is_err());
        for slot in [put(0, 0, 1), put(1, 1, 1), put(1, 0, 0), put(1, 0, 3)] {
            assert!(check(&[label, slot]).is_err());
        }
        assert!(check(&[Op::Label(1, 0), put(1, 1, 1)]).is_err());
        assert!(check(&[Op::Move(0, 3), first]).is_err());
    }
}
