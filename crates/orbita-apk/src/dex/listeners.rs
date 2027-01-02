//! D8 desugars Java lambdas into final fields, a constructor and one callback.
//! Verify the constructor as a straight-line projection of its arguments.
//! It may not dispatch a framework event, branch, read state or execute code.
use super::*;
use Error::Framework as Bad;
mod button;
mod preference;
mod shared;

pub(super) struct Definition {
    pub owner: usize,
    pub relocated: bool,
    pub kind: ListenerKind,
    pub init: Option<usize>,
    pub parent: Option<usize>,
    shared: Option<shared::Static>,
    pub click: Option<usize>,
    pub fields: usize,
}

pub(super) fn public_ui(owner: &str, call: Call, opcode: u8) -> bool {
    matches!(
        (owner, call, opcode),
        ("Ljava/lang/Object;", Call::ObjectInit, 0x70 | 0x76)
            | (
                ACTIVITY,
                Call::SetTitle | Call::TitleResource | Call::FindView,
                0x6e | 0x74
            )
            | (
                TEXT | BUTTON | EDIT,
                Call::SetText | Call::TextResource | Call::GetText,
                0x6e | 0x74
            )
            | (
                VIEW | TEXT | BUTTON | EDIT,
                Call::GetId | Call::SetVisibility,
                0x6e | 0x74
            )
    )
}

impl Definition {
    pub fn new(owner: usize, relocated: bool, kind: ListenerKind) -> Self {
        Self {
            owner,
            relocated,
            kind,
            init: None,
            parent: None,
            shared: None,
            click: None,
            fields: 0,
        }
    }

    pub fn declare(&mut self, name: &str, proto: &Proto, access: usize, id: usize) -> Result<Call> {
        if name == "<clinit>" {
            return self.declare_static(proto, access, id);
        }
        if access & 8 != 0 {
            return Err(Bad);
        }
        match name {
            "<init>"
                if proto.descriptor.ends_with(")V")
                    && usize::from(proto.count) == self.fields
                    && self.init.replace(id).is_none() =>
            {
                Ok(Call::ListenerInit(id))
            }
            "onItemSelected"
                if self.kind == ListenerKind::Selection
                    && proto.descriptor == ITEM_HANDLER
                    && matches!(access, 1 | 0x11)
                    && self.click.replace(id).is_none() =>
            {
                Ok(Call::Initializer)
            }
            "onPreferenceClick"
                if self.kind == ListenerKind::Preference
                    && proto.descriptor == ONE_PREFERENCE
                    && matches!(access, 1 | 0x11)
                    && self.click.replace(id).is_none() =>
            {
                Ok(Call::Initializer)
            }
            "run"
                if self.kind == ListenerKind::Runnable
                    && proto.descriptor == "()V"
                    && proto.count == 0
                    && matches!(access, 1 | 0x11)
                    && self.click.replace(id).is_none() =>
            {
                Ok(Call::Initializer)
            }
            "onClick"
                if matches!(self.kind, ListenerKind::Activity | ListenerKind::Document)
                    && proto.descriptor == ONE_VIEW
                    && access & 7 == 1
                    && self.click.replace(id).is_none() =>
            {
                Ok(Call::Initializer)
            }
            _ => Err(Bad),
        }
    }

    pub fn constructor(&self, ops: &[Op], registers: usize, params: usize) -> Result<Listener> {
        let receiver = u8::try_from(registers.checked_sub(params).ok_or(Bad)?).map_err(|_| Bad)?;
        let bridge = self.kind == ListenerKind::Selection
            && self.parent.is_some()
            && ops.len() == self.fields + 3;
        if params != self.fields + 1
            || self.fields > 4
            || ops.len() != self.fields + 2 + usize::from(bridge)
            || !matches!(ops.last(), Some(Op::Return(None)))
        {
            return Err(Bad);
        }
        let mut captures = Vec::with_capacity(self.fields);
        let mut base = false;
        let mut marker = None;
        for op in &ops[..ops.len() - 1] {
            match *op {
                // D8 passes a null marker to the checked, empty forwarding
                // constructor. A capture cannot be read after overwriting it.
                Op::Const(r, 0) if bridge && !base && marker.is_none()
                    && r != receiver && captures.len() == self.fields =>
                {
                    marker = Some(r);
                }
                Op::Invoke {
                    target: Call::ObjectInit,
                    argc: 2,
                    args,
                } if bridge && !base && args[0] == receiver && Some(args[1]) == marker => {
                    base = true;
                }
                Op::Invoke {
                    target: Call::ObjectInit,
                    argc: 1,
                    args,
                } if args[0] == receiver && !bridge && !base => base = true,
                Op::Field {
                    store: true,
                    actor,
                    field,
                    register,
                } if actor == receiver && register > receiver => {
                    let arg = register - receiver;
                    if usize::from(arg) >= params
                        || captures
                            .iter()
                            .any(|&(slot, index)| slot == field || index == arg)
                    {
                        return Err(Bad);
                    }
                    captures.push((field, arg));
                }
                _ => return Err(Bad),
            }
        }
        if !base || captures.len() != self.fields {
            return Err(Bad);
        }
        Ok(Listener {
            kind: self.kind,
            click: self.click.ok_or(Bad)?,
            direct: None,
            class_init: self.class_init(),
            captures,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_bridge_requires_the_exact_null_marker_after_capture() {
        let mut def = Definition::new(1, false, ListenerKind::Selection);
        def.init = Some(1);
        def.parent = Some(2);
        def.fields = 1;
        def.click = Some(4);
        let mut ops = [
            Op::Field { store: true, actor: 0, field: 2, register: 1 },
            Op::Const(1, 0),
            Op::Invoke { target: Call::ObjectInit, argc: 2, args: [0, 1, 0, 0, 0] },
            Op::Return(None),
        ];
        let pass = def.constructor(&ops, 2, 2).unwrap();
        assert_eq!(pass.captures, [(2, 1)]);
        for wrong in [Op::Const(1, 7), Op::Const(0, 0)] {
            ops[1] = wrong;
            assert!(def.constructor(&ops, 2, 2).is_err());
        }
        ops[1] = Op::Const(1, 0);
        ops.swap(0, 1);
        assert!(def.constructor(&ops, 2, 2).is_err());
        ops.swap(0, 1);
        def.parent = None;
        assert!(def.constructor(&ops, 2, 2).is_err());
    }

    #[test]
    fn only_matching_immutable_capture_projections_are_accepted() {
        let def = Definition {
            owner: 1,
            relocated: false,
            kind: ListenerKind::Activity,
            init: Some(3),
            parent: None,
            shared: None,
            click: Some(4),
            fields: 2,
        };
        let assign = |field, register| Op::Field {
            store: true,
            actor: 0,
            field,
            register,
        };
        let ops = [
            Op::Invoke {
                target: Call::ObjectInit,
                argc: 1,
                args: [0; 5],
            },
            assign(7, 2),
            assign(8, 1),
            Op::Return(None),
        ];
        let pass = def.constructor(&ops, 3, 3).unwrap();
        assert_eq!(pass.click, 4);
        assert_eq!(&pass.captures, &[(7, 2), (8, 1)]);
        for (index, op) in [
            (
                0,
                Op::Invoke {
                    target: Call::GetService,
                    argc: 1,
                    args: [0; 5],
                },
            ),
            (
                0,
                Op::Invoke {
                    target: Call::ObjectInit,
                    argc: 1,
                    args: [1; 5],
                },
            ),
            (1, Op::Goto(3)),
            (1, assign(8, 2)),
            (1, assign(7, 1)),
            (1, assign(7, 0)),
            (1, assign(7, 3)),
            (
                2,
                Op::Field {
                    store: false,
                    actor: 0,
                    register: 1,
                    field: 8,
                },
            ),
            (3, Op::Return(Some(1))),
        ] {
            let mut bad = ops;
            bad[index] = op;
            assert!(def.constructor(&bad, 3, 3).is_err());
        }
        assert!(def.constructor(&ops, 2, 3).is_err());
    }
}
