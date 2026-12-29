//! One APK-local platform Fragment and one checked, non-back-stack replace.
//! Lifecycle methods are not ordinary invoke targets.
use super::*;
use Error::Framework as Unsupported;

pub(super) const CLASS: &str = "Landroid/app/Fragment;";
const MANAGER: &str = "Landroid/app/FragmentManager;";
const TRANSACTION: &str = "Landroid/app/FragmentTransaction;";
const ATTACH: &str = "(Landroid/app/Activity;)V";
const VIEW_CREATED: &str = "(Landroid/view/View;Landroid/os/Bundle;)V";
const INFLATE: &str =
    "(Landroid/view/LayoutInflater;Landroid/view/ViewGroup;Landroid/os/Bundle;)Landroid/view/View;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FragmentOp {
    Manager,
    SetArguments,
    GetArguments,
    Begin,
    Replace,
    Commit,
    Init,
    BaseInit,
    Attach,
    Create,
    Created,
    Resume,
}

impl FragmentOp {
    pub(in crate::dex) fn accepts(self, opcode: u8) -> bool {
        match self {
            Self::Init | Self::BaseInit => matches!(opcode, 0x70 | 0x76),
            Self::Attach | Self::Create | Self::Created | Self::Resume => {
                matches!(opcode, 0x6f | 0x75)
            }
            _ => matches!(opcode, 0x6e | 0x74),
        }
    }
}

pub(in crate::dex) fn fragment_import(
    owner: &str,
    own: bool,
    name: &str,
    p: &Proto,
) -> Option<Target> {
    use FragmentOp::*;
    let op = match (owner, name, p.descriptor.as_str()) {
        (_, "getFragmentManager", "()Landroid/app/FragmentManager;")
            if owner == ACTIVITY || own =>
        {
            Manager
        }
        (MANAGER, "beginTransaction", "()Landroid/app/FragmentTransaction;") => Begin,
        (
            TRANSACTION,
            "replace",
            "(ILandroid/app/Fragment;Ljava/lang/String;)Landroid/app/FragmentTransaction;",
        ) => Replace,
        (TRANSACTION, "commit", "()I") => Commit,
        (CLASS, "setArguments", BUNDLE) => SetArguments,
        (CLASS, "getArguments", "()Landroid/os/Bundle;") => GetArguments,
        (CLASS, "<init>", "()V") => BaseInit,
        (CLASS, "onAttach", ATTACH) => Attach,
        (CLASS, "onCreate", BUNDLE) => Create,
        (CLASS, "onViewCreated", VIEW_CREATED) => Created,
        (CLASS, "onResume", "()V") => Resume,
        _ => return None,
    };
    Some(Target {
        call: Call::Fragment(op),
        is_static: false,
        argc: p.count + 1,
        returns: matches!(op, Manager | Begin | Replace | Commit | GetArguments),
    })
}

#[derive(Clone, Copy)]
pub(crate) struct Fragment {
    pub init: usize,
    pub attach: Option<usize>,
    pub create: Option<usize>,
    pub view: usize,
    pub created: Option<usize>,
    pub resume: Option<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum Hook {
    Super(FragmentOp),
    View,
}

pub(super) struct Definition {
    pub owner: usize,
    hooks: BTreeMap<usize, Hook>,
}

impl Definition {
    pub fn read(unit: &Tables<'_>, at: usize, bodies: &mut BTreeMap<usize, Body>) -> Result<Self> {
        use FragmentOp::*;
        let d = &unit.d;
        let owner = d.word(at)?;
        if !inheritance::valid_base(unit.class(owner)?)
            || d.word(at + 4)? != 0x11
            || unit.class(d.word(at + 8)?)? != CLASS
            || d.word(at + 12)? != 0
            || d.word(at + 28)? != 0
        {
            return Err(Unsupported);
        }
        let mut p = d.data(d.word(at + 24)?, 1)?;
        // No fields, interfaces, native bodies, initializers or helpers.
        if d.leb(&mut p)? != 0 || d.leb(&mut p)? != 0 || d.leb(&mut p)? != 1 {
            return Err(Unsupported);
        }
        let count = d.leb(&mut p)?;
        if !(1..=5).contains(&count) {
            return Err(Unsupported);
        }
        let mut hooks = BTreeMap::new();
        for (direct, count) in [(true, 1), (false, count)] {
            let mut id = 0usize;
            for _ in 0..count {
                id = id.checked_add(d.leb(&mut p)?).ok_or(Bad)?;
                let access = d.leb(&mut p)?;
                let code = d.data(d.leb(&mut p)?, 4)?;
                let m = unit.methods.get(id).ok_or(Bad)?;
                let name = unit.strings[m.name].as_str();
                let sig = unit.protos[m.signature].descriptor.as_str();
                let hook = match (direct, access, name, sig) {
                    (true, 0x10001, "<init>", "()V") => Hook::Super(BaseInit),
                    (false, 1 | 0x11, "onAttach", ATTACH) => Hook::Super(Attach),
                    (false, 1 | 0x11, "onCreate", BUNDLE) => Hook::Super(Create),
                    (false, 1 | 0x11, "onCreateView", INFLATE) => Hook::View,
                    (false, 1 | 0x11, "onViewCreated", VIEW_CREATED) => Hook::Super(Created),
                    (false, 1 | 0x11, "onResume", "()V") => Hook::Super(Resume),
                    _ => return Err(Unsupported),
                };
                if m.class != owner
                    || d.u16(code + 6)? != 0
                    || hooks.values().any(|h| *h == hook)
                    || hooks.insert(id, hook).is_some()
                    || bodies
                        .insert(
                            id,
                            Body {
                                code,
                                access,
                                bootstrap: None,
                            },
                        )
                        .is_some()
                {
                    return Err(Unsupported);
                }
            }
        }
        Ok(Self { owner, hooks })
    }

    pub fn bind(&self, base: usize) -> Result<Fragment> {
        use FragmentOp::*;
        let find = |wanted| {
            self.hooks
                .iter()
                .find_map(|(&id, &h)| (h == wanted).then_some(base + id))
        };
        Ok(Fragment {
            init: find(Hook::Super(BaseInit)).ok_or(Unsupported)?,
            attach: find(Hook::Super(Attach)),
            create: find(Hook::Super(Create)),
            view: find(Hook::View).ok_or(Unsupported)?,
            created: find(Hook::Super(Created)),
            resume: find(Hook::Super(Resume)),
        })
    }

    pub fn target(&self, id: usize, name: &str, p: &Proto) -> Result<Target> {
        let Some(&h) = self.hooks.get(&id) else {
            // D8 may name the exact checked subclass for inherited methods.
            // Its declared methods were exhausted by read() above.
            return fragment_import(CLASS, false, name, p)
                .filter(|target| {
                    matches!(
                        target.call,
                        Call::Fragment(FragmentOp::SetArguments | FragmentOp::GetArguments)
                    )
                })
                .ok_or(Unsupported);
        };
        Ok(Target {
            call: if h == Hook::Super(FragmentOp::BaseInit) {
                Call::Fragment(FragmentOp::Init)
            } else {
                Call::Initializer
            },
            is_static: false,
            argc: p.count + 1,
            returns: h == Hook::View,
        })
    }

    pub fn verify(
        &self,
        id: usize,
        launcher: bool,
        ops: &[Op],
        registers: usize,
        params: usize,
    ) -> Result<()> {
        use FragmentOp::*;
        let Some(&hook) = self.hooks.get(&id) else {
            // Single construction, no nested transactions or user callbacks
            // invoking lifecycle methods. Dynamic register values are checked
            // again before the queued transaction can change a screen.
            const REQUIRED: u8 = 1 | 2 | 4 | 8 | 16 | 32;
            let mut seen = 0u8;
            for op in ops {
                let bit = match op {
                    Op::NewFragment(_) => 1,
                    Op::Invoke {
                        target: Call::Fragment(kind),
                        ..
                    } => match kind {
                        Init => 2,
                        Manager => 4,
                        Begin => 8,
                        Replace => 16,
                        Commit => 32,
                        SetArguments => 64,
                        _ => return Err(Unsupported),
                    },
                    _ => continue,
                };
                if !launcher || seen & bit != 0 {
                    return Err(Unsupported);
                }
                seen |= bit;
            }
            return if !launcher || seen & REQUIRED == REQUIRED {
                Ok(())
            } else {
                Err(Unsupported)
            };
        };
        let (last, body) = ops.split_last().ok_or(Bad)?;
        let remaining = match hook {
            Hook::Super(kind) => {
                let Some((
                    Op::Invoke {
                        target: Call::Fragment(actual),
                        argc,
                        args,
                    },
                    rest,
                )) = body.split_first()
                else {
                    return Err(Unsupported);
                };
                let start = registers.checked_sub(params).ok_or(Bad)?;
                if *actual != kind
                    || usize::from(*argc) != params
                    || params > args.len()
                    || !args[..params]
                        .iter()
                        .map(|&r| usize::from(r))
                        .eq(start..registers)
                    || !matches!(last, Op::Return(None))
                    || kind != Created && !rest.is_empty()
                {
                    return Err(Unsupported);
                }
                rest
            }
            Hook::View if matches!(last, Op::Return(Some(_))) => body,
            _ => return Err(Unsupported),
        };
        // Only prepare this fragment's views. No user actions, reads of
        // Activity fields, implicit delegation, branches or local calls.
        let mut inflate = false;
        for op in remaining {
            match op {
                Op::Invoke {
                    target: Call::InflateDetached,
                    ..
                } if hook == Hook::View && !inflate => inflate = true,
                Op::Invoke {
                    target:
                        Call::FindDescendant
                        | Call::SetVisibility
                        | Call::SetText
                        | Call::TextResource
                        | Call::Fragment(GetArguments)
                        | Call::Navigate(Navigation::Bundle(BundleOp::ReadText)),
                    ..
                }
                | Op::Const(..)
                | Op::Label(..)
                | Op::Cast(..)
                | Op::Move(..)
                | Op::Result(_) => {}
                _ => return Err(Unsupported),
            }
        }
        if hook == Hook::View && !inflate {
            return Err(Unsupported);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragment_screen_requires_real_super_and_rejects_other_code() {
        let def = Definition {
            owner: 1,
            hooks: BTreeMap::from([(0, Hook::Super(FragmentOp::Attach)), (1, Hook::View)]),
        };
        let attach = |kind, receiver| Op::Invoke {
            target: Call::Fragment(kind),
            argc: 2,
            args: [receiver, 2, 0, 0, 0],
        };
        let ret = Op::Return(None);
        let valid = attach(FragmentOp::Attach, 1);
        let check = |ops: &[Op]| def.verify(0, false, ops, 3, 2);
        assert!(check(&[valid, ret]).is_ok());
        assert!(check(&[ret]).is_err());
        assert!(check(&[attach(FragmentOp::Attach, 0), ret]).is_err());
        assert!(check(&[attach(FragmentOp::Create, 1), ret]).is_err());
        assert!(check(&[valid, valid, ret]).is_err());
        assert!(def.verify(1, false, &[Op::Return(Some(0))], 4, 4).is_err());
        assert!(
            def.verify(2, false, &[Op::NewFragment(1), ret], 3, 2)
                .is_err()
        );
        assert!(
            def.verify(2, true, &[Op::NewFragment(1), ret], 3, 2)
                .is_err()
        );
        assert!(!FragmentOp::Create.accepts(0x6e));
        assert!(!FragmentOp::Init.accepts(0x6f));
        assert!(!FragmentOp::Replace.accepts(0x71));
        assert!(!FragmentOp::Commit.accepts(0x72));
    }
}
