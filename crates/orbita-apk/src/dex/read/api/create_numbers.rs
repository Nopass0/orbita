//! Verify the packed number-width switch including the fallback
//! constructor's guard and exception path.
use super::*;

#[derive(Clone)]
pub(crate) struct Numeric {
    pub kind: u16,
    pub constructor: Body,
    pub field: u16,
    pub size: Option<u16>,
    pub object: usize,
    name: String,
}
impl Numeric {
    pub(crate) fn key(&self, file: u16) -> usize {
        self.constructor.key(file)
    }
}
#[derive(Clone)]
pub(crate) struct Numbers {
    pub method: Body,
    pub classes: [Numeric; 3],
}
impl Numbers {
    pub(crate) fn key(&self, file: u16) -> usize {
        self.method.key(file)
    }
    pub(crate) fn bodies(&self) -> [&Body; 4] {
        let [padded, two, plain] = &self.classes;
        [
            &self.method,
            &padded.constructor,
            &two.constructor,
            &plain.constructor,
        ]
    }
    pub(super) fn validate(
        &self,
        loader: &SignedClassPath,
        printing: &Printing,
        link: &Pattern,
    ) -> Result<()> {
        if usize::from(self.method.id) != link.number || link.scanner.is_none() {
            return Err(Bad);
        }
        for class in &self.classes {
            let path = class
                .name
                .strip_prefix('L')
                .and_then(|p| p.strip_suffix(';'))
                .ok_or(Bad)?;
            let loc = loader.lookup(&path.replace('/', "."))?.ok_or(Bad)?;
            if loc.file != usize::from(link.file)
                || loc.type_id != usize::from(class.kind)
                || loc.descriptor != class.name
                || class.object != printing.object
            {
                return Err(Bad);
            }
        }
        Ok(())
    }
}
fn store(c: &mut Decoder<'_, '_, '_>, receiver: u8, src: u8, field: u16) -> Result<()> {
    c.fixed(
        u16::from_le_bytes([0x59, (receiver << 4) | src]),
        Op::Field {
            store: true,
            actor: receiver,
            register: src,
            field,
        },
    )?;
    c.require(field)
}
fn numeric(
    s: &mut Symbols<'_, '_>,
    owner: &DexClass,
    bound: &Bound,
    kind: u16,
    suffix: &str,
    padded: bool,
) -> Result<Numeric> {
    let prefix = owner.descriptor.strip_suffix(';').ok_or(Bad)?;
    let name = alloc::format!("{prefix}${suffix};");
    let (def, class) = lookup(s, owner.file, kind)?;
    if class.descriptor != name
        || class.access != 0
        || class.parent.as_deref() != Some(OBJECT)
        || class.interfaces.as_slice() != core::slice::from_ref(&bound.number)
        || class.method("<clinit>", "()V").is_some()
        || class.static_fields != 0
        || class.instance_fields != 1 + usize::from(padded)
    {
        return Err(Bad);
    }
    let members = members(s, def, &class)?;
    let mut slot = |which: &str| -> Result<u16> {
        let m = members.get(which).ok_or(Bad)?;
        if m.flags != 0x12 || s.ty(usize::from(m.ty))? != "I" {
            return Err(Bad);
        }
        Ok(m.id)
    };
    let field = slot("mField")?;
    let size = if padded { Some(slot("mSize")?) } else { None };
    let (shape, sig, receiver) = if padded {
        ((4, 3, 1, 17), "(II)V", 1)
    } else {
        ((2, 2, 1, 6), "(I)V", 0)
    };
    let ctor = class.method("<init>", sig).ok_or(Bad)?;
    if ctor.access != 0x10000 || !ctor.direct || ctor.code_offset.is_none() {
        return Err(Bad);
    }
    let mut c = Decoder::plain(s, &class, ctor, shape)?;
    let object = c.invoke(0x70, &[receiver], OBJECT, "<init>", "()V")?;
    if let Some(width) = size {
        cases::small(&mut c, 0, 3)?;
        c.fixed(
            0x0334,
            Op::If {
                condition: 2,
                left: 3,
                right: Some(0),
                target: 6,
            },
        )?;
        c.require(7)?;
        store(&mut c, 1, 2, field)?;
        store(&mut c, 1, 3, width)?;
        c.fixed(0x000e, Op::Return(None))?;
        c.allocate(0, ARGUMENT)?;
        c.invoke(0x70, &[0], ARGUMENT, "<init>", "()V")?;
        c.fixed(0x0027, Op::Startup(StartupOp::Throw(0, 16)))?;
    } else {
        store(&mut c, 0, 1, field)?;
        c.fixed(0x000e, Op::Return(None))?;
    }
    Ok(Numeric {
        kind,
        constructor: c.finish(ctor)?,
        field,
        size,
        object,
        name,
    })
}
pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    owner: &DexClass,
    method: &DexMethod,
    bound: &Bound,
) -> Result<Numbers> {
    let code = File(s.d.at(method.code_offset.ok_or(Bad)? + 16, 60)?);
    let classes = [
        numeric(
            s,
            owner,
            bound,
            code.u16(8)? as u16,
            "PaddedNumberField",
            true,
        )?,
        numeric(
            s,
            owner,
            bound,
            code.u16(20)? as u16,
            "TwoDigitNumberField",
            false,
        )?,
        numeric(
            s,
            owner,
            bound,
            code.u16(32)? as u16,
            "UnpaddedNumberField",
            false,
        )?,
    ];
    let mut c = Decoder::plain(s, owner, method, (4, 3, 3, 30))?;
    c.require(0x032b)?;
    c.require(22)?;
    c.require(0)?;
    // The signed first key is 1. A miss falls through to PaddedNumberField.
    for (key, target) in [(1, 8), (2, 5)] {
        c.emit(Op::Case {
            register: 3,
            key,
            target,
        });
    }
    for class in &classes {
        if c.allocate(0, &class.name)? != class.kind {
            return Err(Bad);
        }
        let (args, sig): (&[u8], &str) = if class.size.is_some() {
            (&[0, 2, 3], "(II)V")
        } else {
            (&[0, 2], "(I)V")
        };
        if c.invoke(0x70, args, &class.name, "<init>", sig)? != usize::from(class.constructor.id) {
            return Err(Bad);
        }
        c.fixed(0x0011, Op::Return(Some(0)))?;
    }
    // Alignment, packed payload, key and both signed offsets (low/high).
    for word in [0, 0x0100, 2, 1, 0, 15, 0, 9, 0] {
        c.require(word)?;
    }
    Ok(Numbers {
        method: c.finish(method)?,
        classes,
    })
}
