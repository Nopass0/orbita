//! One APK-local platform Fragment and one checked, non-back-stack replace.
//! Lifecycle methods are not ordinary invoke targets.
use super::*;
use Error::Framework as Unsupported;
mod options;
pub(super) mod query;
mod route;
pub(super) mod settings;
pub(super) mod slots;

pub(super) const CLASS: &str = "Landroid/app/Fragment;";
pub(super) const SETTINGS: &str = "Landroid/preference/PreferenceFragment;";
const MANAGER: &str = "Landroid/app/FragmentManager;";
const TRANSACTION: &str = "Landroid/app/FragmentTransaction;";
const CREATE_MENU: &str = "(Landroid/view/Menu;Landroid/view/MenuInflater;)V";
const SELECT: &str = "(Landroid/view/MenuItem;)Z";
const ATTACH: &str = "(Landroid/app/Activity;)V";
const VIEW_CREATED: &str = "(Landroid/view/View;Landroid/os/Bundle;)V";
const INFLATE: &str =
    "(Landroid/view/LayoutInflater;Landroid/view/ViewGroup;Landroid/os/Bundle;)Landroid/view/View;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FragmentOp {
    Manager,
    SetArguments,
    GetArguments,
    HostActivity,
    HostResources,
    Defaults,
    Begin,
    Replace,
    Commit,
    Init,
    BaseInit,
    Attach,
    Create,
    Created,
    Resume,
    HasOptions,
    StartForResult,
    AddPreferences,
    FindPreference,
    RemovePreference,
    SetSummary,
    SetPreferenceClick,
    OpenLink,
    CreateMenu,
    InflateMenu,
    FindItem,
    ShowItem,
    ItemId,
}

impl FragmentOp {
    pub(in crate::dex) fn accepts(self, opcode: u8) -> bool {
        match self {
            Self::Init | Self::BaseInit => matches!(opcode, 0x70 | 0x76),
            Self::Attach | Self::Create | Self::Created | Self::Resume | Self::CreateMenu => {
                matches!(opcode, 0x6f | 0x75)
            }
            Self::FindItem | Self::ItemId | Self::ShowItem => matches!(opcode, 0x72 | 0x78),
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
        (CLASS | SETTINGS, "getActivity", "()Landroid/app/Activity;") => HostActivity,
        (CLASS | SETTINGS, "getResources", "()Landroid/content/res/Resources;") => HostResources,
        (CLASS, "startActivityForResult", "(Landroid/content/Intent;I)V") => StartForResult,
        (CLASS | SETTINGS, "<init>", "()V") => BaseInit,
        (SETTINGS, "addPreferencesFromResource", "(I)V") => AddPreferences,
        (
            SETTINGS,
            "findPreference",
            "(Ljava/lang/CharSequence;)Landroid/preference/Preference;",
        ) => FindPreference,
        (
            "Landroid/preference/PreferenceCategory;" | "Landroid/preference/PreferenceGroup;",
            "removePreference",
            "(Landroid/preference/Preference;)Z",
        ) => RemovePreference,
        ("Landroid/preference/Preference;", "setSummary", "(Ljava/lang/CharSequence;)V") => {
            SetSummary
        }
        (
            "Landroid/preference/Preference;",
            "setOnPreferenceClickListener",
            "(Landroid/preference/Preference$OnPreferenceClickListener;)V",
        ) => SetPreferenceClick,
        (CLASS | SETTINGS, "startActivity", "(Landroid/content/Intent;)V") => OpenLink,
        (CLASS, "onAttach", ATTACH) => Attach,
        (CLASS | SETTINGS, "onCreate", BUNDLE) => Create,
        (CLASS | SETTINGS, "onViewCreated", VIEW_CREATED) => Created,
        (CLASS | SETTINGS, "onResume", "()V") => Resume,
        (CLASS, "setHasOptionsMenu", "(Z)V") => HasOptions,
        (CLASS, "onCreateOptionsMenu", CREATE_MENU) => CreateMenu,
        ("Landroid/view/MenuInflater;", "inflate", "(ILandroid/view/Menu;)V") => InflateMenu,
        ("Landroid/view/Menu;", "findItem", "(I)Landroid/view/MenuItem;") => FindItem,
        ("Landroid/view/MenuItem;", "getItemId", "()I") => ItemId,
        ("Landroid/view/MenuItem;", "setVisible", "(Z)Landroid/view/MenuItem;") => ShowItem,
        _ => return None,
    };
    Some(Target {
        call: Call::Fragment(op),
        is_static: false,
        argc: p.count + 1,
        returns: matches!(
            op,
            Manager
                | Begin
                | Replace
                | Commit
                | GetArguments
                | HostActivity
                | HostResources
                | FindItem
                | FindPreference
                | RemovePreference
                | ItemId
                | ShowItem
        ),
    })
}

#[derive(Clone, Copy)]
pub(crate) struct Fragment {
    pub init: usize,
    pub attach: Option<usize>,
    pub create: Option<usize>,
    pub view: Option<usize>,
    pub created: Option<usize>,
    pub resume: Option<usize>,
    pub defaults: Option<usize>,
    pub options: Option<usize>,
    pub select: Option<usize>,
    pub result: Option<usize>,
    pub document_name: Option<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum Hook {
    Super(FragmentOp),
    View,
    Select,
    Result,
    Defaults,
}

pub(super) struct Definition {
    pub owner: usize,
    relocated: bool,
    pub(super) settings: bool,
    pub(super) zero: Option<(u16, Field)>,
    pub slots: BTreeMap<u16, FragmentField>,
    hooks: BTreeMap<usize, Hook>,
}

impl Definition {
    pub fn read(
        unit: &Tables<'_>,
        at: usize,
        package: &str,
        bodies: &mut BTreeMap<usize, Body>,
    ) -> Result<Self> {
        use FragmentOp::*;
        let d = &unit.d;
        let owner = d.word(at)?;
        let settings = unit.class(d.word(at + 8)?)? == SETTINGS;
        if !inheritance::valid_base(unit.class(owner)?)
            || d.word(at + 4)? != 0x11
            || !matches!(unit.class(d.word(at + 8)?)?, CLASS | SETTINGS)
            || d.word(at + 12)? != 0
        {
            return Err(Unsupported);
        }
        let slots::Layout {
            zero,
            instances,
            virtuals: count,
            start: mut p,
        } = slots::layout(unit, at)?;
        if instances > 8 || (settings && (instances != 0 || count > 3)) {
            return Err(Unsupported);
        }
        let slots = slots::read(unit, owner, &mut p, instances)?;
        if !(1..=8).contains(&count) {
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
                    (false, 1 | 0x11, "onCreateOptionsMenu", CREATE_MENU) => {
                        Hook::Super(CreateMenu)
                    }
                    (false, 1 | 0x11, "onOptionsItemSelected", SELECT) => Hook::Select,
                    (false, 1 | 0x11, "onActivityResult", web::RESULT) => Hook::Result,
                    (false, 0x11, name, "()Landroid/content/SharedPreferences;")
                        if !name.is_empty() && !name.starts_with('<') =>
                    {
                        Hook::Defaults
                    }
                    _ => return Err(Unsupported),
                };
                if settings && !matches!(hook, Hook::Super(BaseInit | Create | Created | Resume)) {
                    return Err(Unsupported);
                }
                if hook == Hook::Defaults
                    && (d.word(code + 12)? != 9
                        || d.u16(code + 22)? & 255 != 0x0c
                        || d.u16(code + 30)? & 255 != 0x0c
                        || d.u16(code + 32)? & 255 != 0x11)
                {
                    return Err(Unsupported);
                }
                if m.class != owner
                    || (d.u16(code + 6)? != 0 && hook != Hook::Result)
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
        // Binding to an out-of-package class also requires the actual
        // launcher path checked below, in this same signed DEX.
        let relocated = inheritance::namespace(unit.class(owner)?) != package;
        Ok(Self {
            owner,
            relocated,
            settings,
            zero,
            slots,
            hooks,
        })
    }

    pub fn bind(&self, base: usize, buttons: bool) -> Result<Fragment> {
        use FragmentOp::*;
        let find = |wanted| {
            self.hooks
                .iter()
                .find_map(|(&id, &h)| (h == wanted).then_some(base + id))
        };
        let options = find(Hook::Super(CreateMenu));
        let select = find(Hook::Select);
        let result = find(Hook::Result);
        let view = find(Hook::View);
        if self.settings != view.is_none()
            || (self.settings && (buttons || find(Hook::Super(Create)).is_none()))
        {
            return Err(Unsupported);
        }
        if options.is_some() != select.is_some()
            || (result.is_some() && select.is_none() && !buttons)
            || (buttons && result.is_none())
            || (options.is_some() && find(Hook::Super(Create)).is_none())
        {
            return Err(Unsupported);
        }
        Ok(Fragment {
            document_name: None,
            options,
            select,
            result,
            init: find(Hook::Super(BaseInit)).ok_or(Unsupported)?,
            attach: find(Hook::Super(Attach)),
            create: find(Hook::Super(Create)),
            view,
            created: find(Hook::Super(Created)),
            resume: find(Hook::Super(Resume)),
            defaults: find(Hook::Defaults),
        })
    }

    pub fn target(&self, id: usize, name: &str, p: &Proto) -> Result<Target> {
        let Some(&h) = self.hooks.get(&id) else {
            // D8 may name the exact checked subclass for inherited methods.
            // Its declared methods were exhausted by read() above.
            if self.settings {
                return fragment_import(SETTINGS, false, name, p)
                    .filter(|target| {
                        matches!(
                            target.call,
                            Call::Fragment(
                                FragmentOp::AddPreferences
                                    | FragmentOp::FindPreference
                                    | FragmentOp::OpenLink
                                    | FragmentOp::HostActivity
                                    | FragmentOp::HostResources
                            )
                        )
                    })
                    .ok_or(Unsupported);
            }
            return fragment_import(CLASS, false, name, p)
                .filter(|target| {
                    matches!(
                        target.call,
                        Call::Fragment(
                            FragmentOp::StartForResult
                                | FragmentOp::SetArguments
                                | FragmentOp::HasOptions
                                | FragmentOp::GetArguments
                                | FragmentOp::HostActivity
                                | FragmentOp::HostResources
                        )
                    )
                })
                .ok_or(Unsupported);
        };
        Ok(Target {
            call: match h {
                Hook::Super(FragmentOp::BaseInit) => Call::Fragment(FragmentOp::Init),
                Hook::Defaults => Call::Fragment(FragmentOp::Defaults),
                _ => Call::Initializer,
            },
            is_static: false,
            argc: p.count + 1,
            returns: matches!(h, Hook::View | Hook::Defaults | Hook::Select),
        })
    }

    pub fn result(
        &self,
        id: usize,
        ops: &[Op],
        registers: usize,
        params: usize,
    ) -> Result<Option<usize>> {
        if self.hooks.get(&id) != Some(&Hook::Result) {
            return Err(Unsupported);
        }
        options::document(&self.slots, ops, registers, params)
    }

    pub fn is_selection(&self, id: usize) -> bool {
        self.hooks.get(&id) == Some(&Hook::Select)
    }

    pub fn verify(
        &self,
        id: usize,
        launcher: bool,
        ops: &[Op],
        registers: usize,
        params: usize,
        guarded: bool,
    ) -> Result<()> {
        use FragmentOp::*;
        let Some(&hook) = self.hooks.get(&id) else {
            // Single construction, no nested transactions or user callbacks
            // invoking lifecycle methods. Dynamic register values are checked
            // again before the queued transaction can change a screen.
            const REQUIRED: u8 = 1 | 2 | 4 | 8 | 16 | 32;
            let mut seen = 0u8;
            let mut extra = 0u8;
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
                if !launcher {
                    return Err(Unsupported);
                }
                if seen & bit != 0 {
                    // A conditional creation may duplicate only new-instance
                    // and its direct constructor, each at most once.
                    if bit > 2 || extra & bit != 0 {
                        return Err(Unsupported);
                    }
                    extra |= bit;
                }
                seen |= bit;
            }
            if launcher {
                if seen & REQUIRED != REQUIRED {
                    return Err(Unsupported);
                }
                if self.relocated || extra != 0 {
                    route::check(ops, guarded)?;
                }
            }
            return Ok(());
        };
        if self.settings && hook == Hook::Super(Create) {
            return settings::creation(ops, registers, params, guarded).map(|_| ());
        }
        if hook == Hook::Select {
            let result = self.hooks.values().any(|h| *h == Hook::Result);
            return options::selection(&self.slots, ops, registers, params, result);
        }
        if hook == Hook::Result {
            return Err(Unsupported);
        }
        if hook == Hook::Defaults {
            return verify_defaults(ops, registers, params);
        }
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
                    || !matches!(kind, BaseInit | Created | Create | CreateMenu)
                        && !(self.settings && kind == Resume)
                        && !rest.is_empty()
                {
                    return Err(Unsupported);
                }
                if self.settings && matches!(kind, Created | Resume) {
                    return settings::prepare(kind, rest, start, params, guarded);
                }
                if kind == CreateMenu {
                    return options::inflate(&self.slots, start, rest);
                }
                if kind == Create {
                    let enabled = self
                        .hooks
                        .values()
                        .any(|&hook| hook == Hook::Super(CreateMenu));
                    return options::enable(start, rest, enabled);
                }
                if kind == BaseInit {
                    return slots::initializers(&self.slots, start, rest);
                }
                rest
            }
            Hook::View if matches!(last, Op::Return(Some(_))) => body,
            _ => return Err(Unsupported),
        };
        // Only prepare this fragment's views. No user actions, reads of
        // Activity fields, implicit delegation, branches or arbitrary local calls.
        let mut inflate = false;
        let mut rest = remaining;
        while let Some((op, next)) = rest.split_first() {
            rest = next;
            match op {
                Op::NewListener(dst, init) if hook == Hook::View && inflate => {
                    // The owning fragment registers this exact instance on
                    // its own detached page. No arbitrary calls in between.
                    let [
                        Op::Invoke {
                            target: Call::ListenerInit(bound),
                            argc: 2,
                            args: ctor,
                        },
                        Op::Invoke {
                            target: Call::SetListener,
                            argc: 2,
                            args: listener,
                        },
                        tail @ ..,
                    ] = rest
                    else {
                        return Err(Unsupported);
                    };
                    if bound != init
                        || ctor[0] != *dst
                        || listener[1] != *dst
                        || usize::from(ctor[1]) != registers.checked_sub(params).ok_or(Bad)?
                        || ctor[1] == *dst
                        || listener[0] == *dst
                    {
                        return Err(Unsupported);
                    }
                    rest = tail;
                }
                Op::Field {
                    store,
                    actor,
                    field,
                    ..
                } if usize::from(*actor) == registers.checked_sub(params).ok_or(Bad)?
                    && self
                        .slots
                        .get(field)
                        .is_some_and(|s| *s != FragmentField::MenuItem)
                    && (!*store
                        || (hook == Hook::View
                            && inflate
                            && matches!(self.slots[field], FragmentField::View(_)))) => {}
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
                        | Call::Fragment(GetArguments | HostActivity | HostResources | Defaults)
                        | Call::ResourceString
                        | Call::Display(DisplayOp::PixelOffset | DisplayOp::PixelSize)
                        | Call::Preferences(
                            Access::DefaultStore
                            | Access::Text
                            | Access::Int
                            | Access::Flag
                            | Access::Contains,
                        )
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

// An obfuscated name has no special meaning. The complete helper must
// forward the real Activity to the static default store API and return its
// untouched result. Invocation still runs this same linked method.
pub(super) fn verify_defaults(ops: &[Op], registers: usize, params: usize) -> Result<()> {
    let [
        Op::Invoke {
            target: Call::Fragment(FragmentOp::HostActivity),
            argc: 1,
            args: source,
        },
        Op::Result(host),
        Op::Invoke {
            target: Call::Preferences(Access::DefaultStore),
            argc: 1,
            args: input,
        },
        Op::Result(store),
        Op::Return(Some(result)),
    ] = ops
    else {
        return Err(Unsupported);
    };
    if params != 1
        || usize::from(source[0]) + 1 != registers
        || *host != input[0]
        || store != result
    {
        return Err(Unsupported);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_screen_requires_the_exact_host_and_read_only_default_store_return() {
        let invoke = |target, reg| Op::Invoke {
            target,
            argc: 1,
            args: [reg, 0, 0, 0, 0],
        };
        let body = [
            invoke(Call::Fragment(FragmentOp::HostActivity), 1),
            Op::Result(0),
            invoke(Call::Preferences(Access::DefaultStore), 0),
            Op::Result(0),
            Op::Return(Some(0)),
        ];
        assert!(verify_defaults(&body, 2, 1).is_ok());
        assert!(verify_defaults(&body, 2, 0).is_err());
        assert!(verify_defaults(&body, 3, 1).is_err());
        for (at, op) in [
            (0, invoke(Call::Fragment(FragmentOp::HostResources), 1)),
            (1, Op::Result(1)),
            (2, invoke(Call::Preferences(Access::Edit), 0)),
            (2, invoke(Call::Preferences(Access::DefaultStore), 1)),
            (3, Op::Result(1)),
            (4, Op::Return(Some(1))),
        ] {
            let mut changed = body;
            changed[at] = op;
            assert!(verify_defaults(&changed, 2, 1).is_err());
        }
    }

    #[test]
    fn fragment_screen_requires_real_super_and_rejects_other_code() {
        let def = Definition {
            owner: 1,
            relocated: false,
            settings: false,
            zero: None,
            slots: BTreeMap::new(),
            hooks: BTreeMap::from([(0, Hook::Super(FragmentOp::Attach)), (1, Hook::View)]),
        };
        let attach = |kind, receiver| Op::Invoke {
            target: Call::Fragment(kind),
            argc: 2,
            args: [receiver, 2, 0, 0, 0],
        };
        let ret = Op::Return(None);
        let valid = attach(FragmentOp::Attach, 1);
        let check = |ops: &[Op]| def.verify(0, false, ops, 3, 2, false);
        assert!(check(&[valid, ret]).is_ok());
        assert!(check(&[ret]).is_err());
        assert!(check(&[attach(FragmentOp::Attach, 0), ret]).is_err());
        assert!(check(&[attach(FragmentOp::Create, 1), ret]).is_err());
        assert!(check(&[valid, valid, ret]).is_err());
        assert!(
            def.verify(1, false, &[Op::Return(Some(0))], 4, 4, false)
                .is_err()
        );
        assert!(
            def.verify(2, false, &[Op::NewFragment(1), ret], 3, 2, false)
                .is_err()
        );
        assert!(
            def.verify(2, true, &[Op::NewFragment(1), ret], 3, 2, false)
                .is_err()
        );
        assert!(!FragmentOp::Create.accepts(0x6e));
        assert!(!FragmentOp::Init.accepts(0x6f));
        assert!(!FragmentOp::Replace.accepts(0x71));
        assert!(!FragmentOp::Commit.accepts(0x72));
    }
}
