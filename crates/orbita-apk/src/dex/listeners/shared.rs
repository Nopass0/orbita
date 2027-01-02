//! Only a public final, capture-free Runnable may own the single,
//! unencoded field of its own exact type. Keep its private constructor
//! inaccessible to the host. Its real `<clinit>` is compiled and entered
//! lazily on the host Activity's first sget-object.
use super::*;

pub(super) struct Static {
    field: u16,
    initializer: Option<usize>,
}

impl Definition {
    pub fn layout(
        &self,
        statics: usize,
        instances: usize,
        direct: usize,
        virtuals: usize,
        values: usize,
    ) -> bool {
        match (statics, instances, direct, virtuals) {
            (0, 0..=4, 1, 1) => true,
            (1, 0, 2, 1) => self.kind == ListenerKind::Runnable && !self.relocated && values == 0,
            _ => false,
        }
    }

    pub fn static_field(
        &mut self,
        flags: usize,
        access: usize,
        owner: &str,
        ty: &str,
        key: usize,
    ) -> Result<Field> {
        if self.kind != ListenerKind::Runnable
            || self.relocated
            || self.shared.is_some()
            || owner != ty
            || !matches!(flags, 0x11 | 0x1011)
            || !matches!(access, 0x19 | 0x1019)
        {
            return Err(Bad);
        }
        self.shared = Some(Static {
            field: u16::try_from(key).map_err(|_| Bad)?,
            initializer: None,
        });
        Ok(Field::SharedTask)
    }

    pub fn method(&self, name: &str, direct: bool, access: usize) -> bool {
        if direct && self.shared.is_some() {
            return matches!(
                (name, access),
                ("<init>", 0x10002 | 0x11002) | ("<clinit>", 0x10008 | 0x11008)
            );
        }
        access & 8 == 0
            && name
                == if direct {
                    "<init>"
                } else {
                    match self.kind {
                        ListenerKind::Preference => "onPreferenceClick",
                        ListenerKind::Selection => "onItemSelected",
                        ListenerKind::Runnable => "run",
                        _ => "onClick",
                    }
                }
    }

    pub fn capture_count(&mut self, total: usize) -> Result<()> {
        self.fields = if self.shared.is_some() {
            if total != 1 {
                return Err(Bad);
            }
            0
        } else {
            total
        };
        Ok(())
    }

    pub(super) fn declare_static(
        &mut self,
        proto: &Proto,
        access: usize,
        id: usize,
    ) -> Result<Call> {
        if !self.method("<clinit>", true, access)
            || proto.descriptor != "()V"
            || proto.count != 0
            || self.fields != 0
        {
            return Err(Bad);
        }
        let initializer = &mut self.shared.as_mut().ok_or(Bad)?.initializer;
        if initializer.is_some() {
            return Err(Bad);
        }
        *initializer = Some(id);
        Ok(Call::Initializer)
    }

    pub fn complete(&self) -> bool {
        self.init.is_some()
            && self.click.is_some()
            && self
                .shared
                .as_ref()
                .is_none_or(|slot| slot.initializer.is_some())
    }

    pub fn class_init(&self) -> Option<usize> {
        self.shared.as_ref()?.initializer
    }

    pub fn constructible(&self, class: usize, caller: usize, method: usize) -> bool {
        if self.shared.is_some() {
            class == caller && self.class_init() == Some(method)
        } else {
            self.owner == caller
        }
    }

    pub fn access(
        &self,
        class: usize,
        caller: usize,
        method: usize,
        field: u16,
        register: u8,
        store: bool,
    ) -> Result<Op> {
        let slot = self.shared.as_ref().ok_or(Bad)?;
        let allowed = if store {
            self.constructible(class, caller, method)
        } else {
            self.owner == caller
        };
        if !allowed || slot.field != field || !self.complete() {
            return Err(Bad);
        }
        Ok(Op::StaticTask {
            store,
            register,
            init: self.init.ok_or(Bad)?,
        })
    }

    pub fn validate_initializer(&self, ops: &[Op], guarded: bool) -> Result<()> {
        let [
            Op::NewListener(dst, init),
            Op::Invoke {
                target: Call::ListenerInit(ctor),
                argc: 1,
                args,
            },
            Op::StaticTask {
                store: true,
                register,
                init: stored,
            },
            Op::Return(None),
        ] = ops
        else {
            return Err(Bad);
        };
        if guarded
            || self.class_init().is_none()
            || self.init != Some(*init)
            || ctor != init
            || stored != init
            || register != dst
            || args[0] != *dst
        {
            return Err(Bad);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_queue_static_task_requires_one_final_self_field_and_no_captures() {
        let mut def = Definition::new(7, false, ListenerKind::Runnable);
        let ty = "Ldemo/Screen$Tick;";
        assert!(def.layout(1, 0, 2, 1, 0));
        assert!(!def.layout(1, 1, 2, 1, 0));
        assert!(!def.layout(1, 0, 2, 1, 42));
        assert!(!def.layout(1, 0, 1, 1, 0));
        let other = Definition::new(7, false, ListenerKind::Activity);
        assert!(!other.layout(1, 0, 2, 1, 0));
        assert!(def.static_field(1, 0x19, ty, ty, 5).is_err());
        assert!(def.static_field(0x11, 0x9, ty, ty, 5).is_err());
        assert!(
            def.static_field(0x11, 0x19, ty, "Ljava/lang/Runnable;", 5)
                .is_err()
        );
        assert_eq!(
            def.static_field(0x11, 0x19, ty, ty, 5),
            Ok(Field::SharedTask)
        );
        assert!(def.static_field(0x11, 0x19, ty, ty, 6).is_err());
        assert!(def.capture_count(2).is_err());
        def.capture_count(1).unwrap();
        assert_eq!(def.fields, 0);
        assert!(!def.method("<init>", true, 0x10001));
        assert!(!def.method("<clinit>", false, 0x10008));
        let proto = Proto {
            descriptor: "()V".into(),
            count: 0,
        };
        assert_eq!(
            def.declare("<init>", &proto, 0x10002, 20),
            Ok(Call::ListenerInit(20))
        );
        assert_eq!(def.declare("run", &proto, 1, 21), Ok(Call::Initializer));
        assert!(!def.complete());
        assert_eq!(
            def.declare("<clinit>", &proto, 0x10008, 22),
            Ok(Call::Initializer)
        );
        assert!(def.declare("<clinit>", &proto, 0x10008, 23).is_err());
        assert!(def.complete());
        assert!(def.constructible(8, 8, 22));
        assert!(!def.constructible(8, 7, 22));
        assert!(!def.constructible(8, 8, 21));
        assert!(def.access(8, 7, 24, 5, 0, false).is_ok());
        assert!(def.access(8, 7, 24, 6, 0, false).is_err());
        assert!(def.access(8, 9, 24, 5, 0, false).is_err());
        assert!(def.access(8, 7, 24, 5, 0, true).is_err());
        let write = def.access(8, 8, 22, 5, 0, true).unwrap();
        let ops = [
            Op::NewListener(0, 20),
            Op::Invoke {
                target: Call::ListenerInit(20),
                argc: 1,
                args: [0; 5],
            },
            write,
            Op::Return(None),
        ];
        assert!(def.validate_initializer(&ops, false).is_ok());
        assert!(def.validate_initializer(&ops, true).is_err());
        assert!(def.validate_initializer(&ops[..3], false).is_err());
        for (position, op) in [
            (0, Op::NewListener(0, 21)),
            (
                1,
                Op::Invoke {
                    target: Call::ListenerInit(22),
                    argc: 1,
                    args: [0; 5],
                },
            ),
            (
                1,
                Op::Invoke {
                    target: Call::ListenerInit(20),
                    argc: 1,
                    args: [1; 5],
                },
            ),
            (
                2,
                Op::StaticTask {
                    store: true,
                    register: 1,
                    init: 20,
                },
            ),
            (
                2,
                Op::StaticTask {
                    store: false,
                    register: 0,
                    init: 20,
                },
            ),
            (3, Op::Return(Some(0))),
        ] {
            let mut changed = ops;
            changed[position] = op;
            assert!(def.validate_initializer(&changed, false).is_err());
        }
    }
}
