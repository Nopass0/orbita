//! The listener class is in another namespace. Validate its public calls,
//! captured receiver and entire request before it can be bound to a view.
use super::*;

impl Definition {
    pub(in crate::dex) fn permits(&self, owner: &str, ty: usize, call: Call, opcode: u8) -> bool {
        if self.kind == ListenerKind::Preference {
            return self.permits_preference(owner, ty, call, opcode);
        }
        if self.kind == ListenerKind::Activity {
            return public_ui(owner, call, opcode);
        }
        match call {
            Call::ObjectInit => public_ui(owner, call, opcode),
            Call::GetClass => owner == "Ljava/lang/Object;" && matches!(opcode, 0x6e | 0x74),
            Call::Navigate(Navigation::InitAction) => {
                owner == intents::INTENT && matches!(opcode, 0x70 | 0x76)
            }
            Call::Navigate(Navigation::AddCategory | Navigation::SetType) => {
                owner == intents::INTENT && matches!(opcode, 0x6e | 0x74)
            }
            Call::Fragment(FragmentOp::StartForResult) => {
                (owner == "Landroid/app/Fragment;" || ty == self.owner)
                    && matches!(opcode, 0x6e | 0x74)
            }
            _ => false,
        }
    }

    pub(in crate::dex) fn document(
        &self,
        ops: &[Op],
        registers: usize,
        params: usize,
        fields: &[Field],
        strings: &[String],
    ) -> Result<()> {
        let [
            Op::ReadListener {
                dst: page,
                actor,
                init,
                field,
            },
            tail @ ..,
        ] = ops
        else {
            return Err(Bad);
        };
        if self.kind != ListenerKind::Document
            || !self.relocated
            || params != 2
            || usize::from(*actor) != registers.checked_sub(params).ok_or(Bad)?
            || Some(*init) != self.init
            || self.fields != 1
            || fields.get(usize::from(*field)) != Some(&Field::ListenerOwner)
        {
            return Err(Bad);
        }
        // D8 may keep a discarded Object.getClass() result for a null
        // check. Execute it on this same verified receiver when present.
        let tail = match tail {
            [
                Op::Invoke {
                    target: Call::GetClass,
                    argc: 1,
                    args,
                },
                rest @ ..,
            ] if args[0] == *page => rest,
            rest => rest,
        };
        let [
            Op::NewIntent(intent),
            options @ ..,
            Op::Const(request, value),
            Op::Invoke {
                target: Call::Fragment(FragmentOp::StartForResult),
                argc: 3,
                args,
            },
            Op::Return(None),
        ] = tail
        else {
            return Err(Bad);
        };
        if options.len() != 6
            || intent == page
            || request == intent
            || request == page
            || u16::try_from(*value).is_err()
            || args[..3] != [*page, *intent, *request]
        {
            return Err(Bad);
        }
        let mut category = false;
        let mut mime = false;
        for (i, pair) in options.chunks_exact(2).enumerate() {
            let [
                Op::Label(src, id),
                Op::Invoke {
                    target: Call::Navigate(op),
                    argc: 2,
                    args,
                },
            ] = pair
            else {
                return Err(Bad);
            };
            if src == page || src == intent || args[..2] != [*intent, *src] {
                return Err(Bad);
            }
            let text = strings.get(usize::from(*id)).ok_or(Bad)?.as_str();
            match (i, op, text) {
                (0, Navigation::InitAction, OPEN_DOCUMENT) => (),
                (1 | 2, Navigation::AddCategory, OPENABLE) => category = true,
                (
                    1 | 2,
                    Navigation::SetType,
                    "text/*" | "text/plain" | "text/markdown" | "text/csv",
                ) => mime = true,
                _ => return Err(Bad),
            }
        }
        if !mime || !category {
            return Err(Bad);
        }
        Ok(())
    }
}
