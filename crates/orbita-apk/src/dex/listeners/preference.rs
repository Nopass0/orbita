//! A relocated Preference listener has no ambient Activity permissions.
//! Its only action is a checked HTTPS request from its own settings page.
use super::*;

impl Definition {
    pub(super) fn permits_preference(
        &self,
        owner: &str,
        ty: usize,
        call: Call,
        opcode: u8,
    ) -> bool {
        match call {
            Call::ObjectInit => public_ui(owner, call, opcode),
            Call::Navigate(Navigation::InitAction) => {
                owner == intents::INTENT && matches!(opcode, 0x70 | 0x76)
            }
            Call::Navigate(Navigation::ParseUri) => {
                owner == "Landroid/net/Uri;" && matches!(opcode, 0x71 | 0x77)
            }
            Call::Navigate(Navigation::SetData) => {
                owner == intents::INTENT && matches!(opcode, 0x6e | 0x74)
            }
            Call::Fragment(FragmentOp::OpenLink) => {
                (matches!(
                    owner,
                    "Landroid/app/Fragment;" | "Landroid/preference/PreferenceFragment;"
                ) || ty == self.owner)
                    && matches!(opcode, 0x6e | 0x74)
            }
            _ => false,
        }
    }

    pub(in crate::dex) fn preference(
        &self,
        ops: &[Op],
        registers: usize,
        params: usize,
        fields: &[Field],
        strings: &[String],
    ) -> Result<()> {
        let [
            Op::ReadListener {
                dst,
                actor,
                init,
                field,
            },
            request @ ..,
            Op::Const(ok, 1),
            Op::Return(Some(result)),
        ] = ops
        else {
            return Err(Bad);
        };
        if self.kind != ListenerKind::Preference
            || !self.relocated
            || params != 2
            || usize::from(*actor) != registers.checked_sub(params).ok_or(Bad)?
            || Some(*init) != self.init
            || self.fields != 1
            || fields.get(usize::from(*field)) != Some(&Field::ListenerOwner)
            || ok != result
        {
            return Err(Bad);
        }
        Self::preference_request(request, *dst, strings)
    }

    pub(in crate::dex) fn preference_request(
        ops: &[Op],
        page: u8,
        strings: &[String],
    ) -> Result<()> {
        use Navigation::*;
        let [
            Op::NewIntent(intent),
            Op::Label(action, verb),
            Op::Invoke {
                target: Call::Navigate(InitAction),
                argc: 2,
                args: new,
            },
            Op::Label(text, address),
            Op::Invoke {
                target: Call::Navigate(ParseUri),
                argc: 1,
                args: parse,
            },
            Op::Result(uri),
            Op::Invoke {
                target: Call::Navigate(SetData),
                argc: 2,
                args: set,
            },
            Op::Invoke {
                target: Call::Fragment(FragmentOp::OpenLink),
                argc: 2,
                args: open,
            },
        ] = ops
        else {
            return Err(Bad);
        };
        let label = |i: u16| strings.get(usize::from(i)).map(String::as_str).ok_or(Bad);
        if *intent == page
            || [action, text, uri]
                .iter()
                .any(|&&r| r == page || r == *intent)
            || new[..2] != [*intent, *action]
            || parse[0] != *text
            || set[..2] != [*intent, *uri]
            || open[..2] != [page, *intent]
            || label(*verb)? != "android.intent.action.VIEW"
            || !crate::activity::preference_link(label(*address)?)
        {
            return Err(Bad);
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn voyage_screen_verifies_the_entire_callback_and_the_literal_destination() {
    let pkg = crate::Package::inspect(include_bytes!("../../../tests/voyage/Voyage.apk").to_vec())
        .unwrap();
    let p = pkg.program.unwrap();
    let (&init, binding) = p.listeners.iter().next().unwrap();
    let method = p.methods[binding.click].as_ref().unwrap();
    let mut def = Definition::new(1, true, ListenerKind::Preference);
    def.init = Some(init);
    def.click = Some(binding.click);
    def.fields = 1;
    let verify = |ops: &[Op], labels: &[String]| {
        def.preference(
            ops,
            method.registers.into(),
            method.params.into(),
            &p.fields,
            labels,
        )
    };
    let ops = &method.ops;
    verify(ops, &p.strings).unwrap();
    for i in 0..ops.len() {
        let mut missing = ops.clone();
        missing.remove(i);
        assert!(verify(&missing, &p.strings).is_err());
    }
    let mut invalid = ops.clone();
    let len = invalid.len();
    invalid[len - 2] = Op::Const(3, 0);
    assert!(verify(&invalid, &p.strings).is_err());
    let Op::Label(_, verb) = ops[2] else { panic!() };
    let mut wrong = p.strings.clone();
    wrong[usize::from(verb)] = "android.intent.action.SEND".into();
    assert!(verify(ops, &wrong).is_err());
    assert!(!def.permits(
        "Landroid/content/Intent;",
        1,
        Call::Navigate(Navigation::SetType),
        0x6e
    ));
    assert!(!def.permits(
        "Landroid/app/Fragment;",
        2,
        Call::Fragment(FragmentOp::OpenLink),
        0x71
    ));
}
