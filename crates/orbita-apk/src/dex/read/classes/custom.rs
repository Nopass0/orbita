//! A drawable class is not a general class loader. Its only parent can be
//! android.view.View, with one instance, no interfaces or class initializer.
//! A shorter method allowlist keeps graphics events out of other services.
use super::*;
#[cfg(test)]
mod tests;

const CTOR: &str = "(Landroid/content/Context;)V";
const DRAW: &str = "(Landroid/graphics/Canvas;)V";
const SIZE: &str = "(IIII)V";
const TOUCH: &str = "(Landroid/view/MotionEvent;)Z";
const MOTION: &str = "Landroid/view/MotionEvent;";

pub(crate) struct Definition {
    pub owner: usize,
    init: usize,
    draw: usize,
    size: Option<usize>,
    touch: Option<usize>,
    fields: Vec<u16>,
    finals: Vec<u16>,
    edits: Vec<usize>,
}

impl Definition {
    pub(in crate::dex::read) fn bind(&self, methods: usize, fields: usize) -> Result<CustomView> {
        Ok(CustomView {
            init: methods + self.init,
            draw: methods + self.draw,
            size: self.size.map(|id| methods + id),
            touch: self.touch.map(|id| methods + id),
            fields: self
                .fields
                .iter()
                .map(|&i| u16::try_from(fields + usize::from(i)).map_err(|_| Error::Limit))
                .collect::<Result<_>>()?,
            edits: self.edits.iter().map(|i| methods + i).collect(),
        })
    }

    pub(in crate::dex::read) fn target(
        &self,
        i: usize,
        m: &Ref,
        owner: &str,
        name: &str,
        proto: &Proto,
        base: usize,
    ) -> Result<Option<Target>> {
        use ViewCall::*;
        let call = if m.class == self.owner {
            match (name, proto.descriptor.as_str()) {
                ("<init>", CTOR) if i == self.init => Init(base + i),
                ("onDraw", DRAW) if i == self.draw => Draw,
                ("onSizeChanged", SIZE) if Some(i) == self.size => Size,
                ("onTouchEvent", TOUCH) if Some(i) == self.touch => Touch,
                ("postInvalidate" | "postInvalidateOnAnimation", "()V") => Post,
                ("getWidth", "()I") => Width,
                ("getHeight", "()I") => Height,
                ("invalidate", "()V") => Invalidate,
                ("setBackgroundColor", "(I)V") => Background,
                _ if self.edits.contains(&i) => Edit(base + i),
                _ => return Err(Error::Framework),
            }
        } else {
            match (owner, name, proto.descriptor.as_str()) {
                (VIEW, "<init>", CTOR) => ParentInit,
                (VIEW, "onDraw", DRAW) => ParentDraw,
                (VIEW, "onSizeChanged", SIZE) if self.size.is_some() => ParentSize,
                (VIEW, "onTouchEvent", TOUCH) if self.touch.is_some() => ParentTouch,
                (VIEW, "postInvalidate" | "postInvalidateOnAnimation", "()V") => Post,
                (VIEW, "invalidate", "()V") => Invalidate,
                (MOTION, method, descriptor) if self.touch.is_some() => {
                    Motion(match (method, descriptor) {
                        ("getAction" | "getActionMasked", "()I") => MotionRead::Action,
                        ("getActionIndex", "()I") => MotionRead::Index,
                        ("getPointerCount", "()I") => MotionRead::PointerCount,
                        ("getPointerId", "(I)I") => MotionRead::Id,
                        ("getX", "()F") => MotionRead::X,
                        ("getY", "()F") => MotionRead::Y,
                        ("getX", "(I)F") => MotionRead::IndexedX,
                        ("getY", "(I)F") => MotionRead::IndexedY,
                        _ => return Err(Error::Framework),
                    })
                }
                _ => return Ok(None),
            }
        };
        Ok(Some(Target {
            call: Call::CustomView(call),
            argc: proto.count + 1,
            is_static: false,
            returns: matches!(call, Width | Height | Motion(_) | ParentTouch | Touch),
        }))
    }

    /// The corresponding hook alone may invoke super. Constructors, draw,
    /// and resize hooks pass unchanged parameters at entry. A touch handler
    /// may delegate an unconsumed MotionEvent after inspecting its action.
    /// No callback may recurse into a local method.
    pub(in crate::dex::read) fn validate(
        &self,
        i: usize,
        owner: usize,
        registers: usize,
        params: usize,
        ops: &[Op],
        guarded: bool,
    ) -> Result<()> {
        use ViewCall::*;
        if self.owner != owner {
            if ops.iter().any(|op| {
                matches!(
                    op,
                    Op::Invoke {
                        target: Call::CustomView(
                            ParentInit
                                | ParentDraw
                                | ParentSize
                                | ParentTouch
                                | Motion(_)
                                | Draw
                                | Size
                                | Touch
                        ),
                        ..
                    }
                )
            }) {
                return Err(Error::Framework);
            }
            return Ok(());
        }
        if guarded || params == 0 || params > registers || ops.is_empty() {
            return Err(Error::Framework);
        }
        let first = u8::try_from(registers - params).map_err(|_| Bad)?;
        if i == self.init
            && !matches!(
                ops.first(),
                Some(Op::Invoke {
                    target: Call::CustomView(ParentInit),
                    ..
                })
            )
        {
            return Err(Error::Framework);
        }
        for (pc, &op) in ops.iter().enumerate() {
            match op {
                Op::Nop
                | Op::Move(..)
                | Op::Const(..)
                | Op::Label(..)
                | Op::Result(..)
                | Op::If { .. }
                | Op::Goto(..)
                | Op::Case { .. }
                | Op::Unary(..)
                | Op::Math { .. }
                | Op::Literal { .. }
                | Op::Decimal(..)
                | Op::CompareFloat { .. }
                | Op::RootLocale(..)
                | Op::UsLocale(..)
                | Op::NewArray(..)
                | Op::PutObject(..)
                | Op::NewFloats(..)
                | Op::FloatArrayCast(..)
                | Op::GetInt(..)
                | Op::PutInt(..)
                | Op::PutArrayInt(..)
                | Op::ArrayLength(..)
                | Op::DisplayRead { .. }
                | Op::NewGraphic(..)
                | Op::GraphicCast(..)
                | Op::DrawingConstant(..)
                | Op::GraphicAccess { .. }
                | Op::DrawRange(..) => {}
                Op::Return(result) if result.is_some() == (self.touch == Some(i)) => {}
                Op::Invoke {
                    target: Call::CustomView(ParentSize),
                    argc: 5,
                    args,
                } if pc == 0
                    && params == 5
                    && self.size == Some(i)
                    && args == [first, first + 1, first + 2, first + 3, first + 4] => {}
                Op::Invoke {
                    target: Call::CustomView(ParentTouch | Motion(_)),
                    ..
                } if self.touch == Some(i) => {}
                Op::Invoke {
                    target: Call::CustomView(Post),
                    ..
                } => {}
                // Field ownership is validated again on the live receiver.
                Op::Field { field, store, .. }
                    if self.fields.binary_search(&field).is_ok()
                        && (!store
                            || (i != self.draw
                                && (i == self.init
                                    || self.finals.binary_search(&field).is_err()))) => {}
                Op::Invoke {
                    target: Call::CustomView(which @ (ParentInit | ParentDraw)),
                    argc: 2,
                    args,
                    ..
                } if pc == 0
                    && params == 2
                    && args[..2] == [first, first + 1]
                    && ((which == ParentInit && i == self.init)
                        || (which == ParentDraw && i == self.draw)) => {}
                Op::Invoke {
                    target: Call::CustomView(Background | Invalidate),
                    ..
                } if i != self.draw => {}
                Op::Invoke {
                    target:
                        Call::CustomView(Width | Height)
                        | Call::Drawing(_)
                        | Call::Display(_)
                        | Call::GetResources
                        | Call::Decimal(_)
                        | Call::FilledArray,
                    ..
                } => {}
                _ => return Err(Error::Framework),
            }
        }
        Ok(())
    }
}

/// Read this class before the declaring Activity, irrespective of DEX order.
/// The closed hierarchy pass rejects any derived class or duplicate owner.
pub(super) fn read(
    unit: &Tables<'_>,
    package: &str,
    fields: &mut [Member<'_>],
    bodies: &mut BTreeMap<usize, Body>,
) -> Result<Option<Definition>> {
    let d = &unit.d;
    let types = unit.type_names();
    let mut found = None;
    for def in d.section(96, 32, MAX_CLASSES)? {
        if types.get(d.word(def + 8)?) != Some(&VIEW) {
            continue;
        }
        let owner = d.word(def)?;
        let name = *types.get(owner).ok_or(Bad)?;
        if found.is_some()
            || package.is_empty()
            || inheritance::namespace(name) != package
            || !inheritance::app_namespace(package.strip_prefix('L').ok_or(Bad)?, '/')
            || !name.ends_with(';')
            || !matches!(d.word(def + 4)?, 0 | 1 | 0x10 | 0x11)
            || d.word(def + 12)? != 0
            || d.word(def + 20)? != 0
        {
            return Err(Error::Framework);
        }
        let mut at = d.word(def + 24)?;
        d.data(at, 1)?;
        let statics = d.leb(&mut at)?;
        let instances = d.leb(&mut at)?;
        let direct = d.leb(&mut at)?;
        let virtuals = d.leb(&mut at)?;
        if statics > 8 || instances > 24 || direct != 1 || !(1..=11).contains(&virtuals) {
            return Err(Error::Framework);
        }
        let mut values = d.word(def + 28)?;
        let supplied = if values == 0 {
            0
        } else {
            d.data(values, 1)?;
            d.leb(&mut values)?
        };
        if supplied > statics {
            return Err(Bad);
        }
        let mut slots = Vec::new();
        let mut finals = Vec::new();
        for (constant, count) in [(true, statics), (false, instances)] {
            let mut key = 0usize;
            for n in 0..count {
                key = key.checked_add(d.leb(&mut at)?).ok_or(Bad)?;
                let access = d.leb(&mut at)?;
                let field = fields.get_mut(key).ok_or(Bad)?;
                if field.class != owner || field.kind.is_some() {
                    return Err(Bad);
                }
                field.kind = Some(if constant {
                    if !matches!(access, 0x18 | 0x19 | 0x1a) || field.ty != "I" {
                        return Err(Error::Framework);
                    }
                    Field::Static(if n < supplied {
                        integer(d, &mut values)?
                    } else {
                        0
                    })
                } else {
                    if !matches!(access, 0 | 2 | 0x10 | 0x12) {
                        return Err(Error::Framework);
                    }
                    let slot = u16::try_from(key).map_err(|_| Error::Limit)?;
                    slots.push(slot);
                    if access & 0x10 != 0 {
                        finals.push(slot);
                    }
                    match field.ty {
                        "I" | "Z" => Field::Int,
                        "F" => Field::Float,
                        "[F" => Field::FloatArray,
                        other => match Graphic::class(other) {
                            Some(kind @ (Graphic::Paint | Graphic::Path | Graphic::RectF)) => {
                                Field::Graphic(kind)
                            }
                            _ => return Err(Error::Framework),
                        },
                    }
                });
            }
        }
        let mut init = None;
        let mut draw = None;
        let mut size = None;
        let mut touch = None;
        let mut edits = Vec::new();
        for (ctor, count) in [(true, direct), (false, virtuals)] {
            let mut key = 0usize;
            for _ in 0..count {
                key = key.checked_add(d.leb(&mut at)?).ok_or(Bad)?;
                let access = d.leb(&mut at)?;
                let code = d.leb(&mut at)?;
                d.data(code, 4)?;
                let m = unit.methods.get(key).ok_or(Bad)?;
                if m.class != owner || code == 0 {
                    return Err(Bad);
                }
                let method = unit.strings.get(m.name).ok_or(Bad)?.as_str();
                let proto = unit.protos.get(m.signature).ok_or(Bad)?.descriptor.as_str();
                match (ctor, method, proto, access) {
                    (true, "<init>", CTOR, 0x10001 | 0x10000) => init = Some(key),
                    (false, "onDraw", DRAW, 4 | 1) if draw.is_none() => draw = Some(key),
                    (false, "onSizeChanged", SIZE, 4 | 1) if size.is_none() => size = Some(key),
                    (false, "onTouchEvent", TOUCH, 1) if touch.is_none() => touch = Some(key),
                    (
                        false,
                        "invalidate"
                        | "getWidth"
                        | "getHeight"
                        | "setBackgroundColor"
                        | "onDraw"
                        | "onSizeChanged"
                        | "onTouchEvent"
                        | "postInvalidate"
                        | "postInvalidateOnAnimation",
                        _,
                        _,
                    ) => return Err(Error::Framework),
                    (false, m, "()V" | "(I)V" | "(F)V" | "(Z)V", 0 | 1 | 0x10 | 0x11)
                        if edits.len() < 8 && !m.starts_with('<') =>
                    {
                        edits.push(key)
                    }
                    _ => return Err(Error::Framework),
                }
                if bodies
                    .insert(
                        key,
                        Body {
                            access,
                            code,
                            bootstrap: None,
                        },
                    )
                    .is_some()
                {
                    return Err(Bad);
                }
            }
        }
        found = Some(Definition {
            owner,
            init: init.ok_or(Error::Framework)?,
            draw: draw.ok_or(Error::Framework)?,
            size,
            touch,
            fields: slots,
            finals,
            edits,
        });
    }
    Ok(found)
}
