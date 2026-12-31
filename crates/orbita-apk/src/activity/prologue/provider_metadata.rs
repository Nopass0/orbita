//! A signed helper uses the PackageManager and the resolved ProviderInfo
//! of the active installation. Only verified XML enters the event.
use super::*;

// Check the branch and optional alignment nop that the CPU has already
// executed before yielding to the next service. No register is written.
pub(super) fn site(
    ops: &[Op],
    condition: u8,
    value: Value,
    from: usize,
    target: u16,
    actual: usize,
    cost: usize,
) -> bool {
    let non_null = match value {
        Value::Object(_) => true,
        Value::Int(0) => false,
        _ => return false,
    };
    if condition > 1 {
        return false;
    }
    let start = if non_null == (condition == 1) {
        usize::from(target)
    } else {
        from + 1
    };
    let padding = usize::from(matches!(ops.get(start), Some(Op::Nop)));
    cost == 2 + padding && actual == start + padding && actual < ops.len()
}

impl State {
    pub(super) fn require_parser(&self, handle: Value) -> Result<()> {
        let Value::Object(index) = handle else {
            return Err(Bad);
        };
        let Some(Object::XmlParser(id)) = self.objects.get(index) else {
            return Err(Bad);
        };
        if *id != self.resolved()? {
            return Err(Bad);
        }
        Ok(())
    }

    fn resolved_info(&self, handle: Value) -> Result<u32> {
        let Value::Object(index) = handle else {
            return Err(Bad);
        };
        let Some(Object::ResolvedInfo(id)) = self.objects.get(index) else {
            return Err(Bad);
        };
        if *id != self.resolved()? {
            return Err(Bad);
        }
        Ok(*id)
    }
}

impl<'a> Event<'a> {
    pub(super) fn metadata_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let parser = start.parser.as_ref().ok_or(Bad)?;
        let xml = parser.xml.as_ref().ok_or(Bad)?;
        let a = state.attachment.as_ref().ok_or(Bad)?;
        let ctx = self.checked_context()?;
        if a.uid != ctx.source.uid
            || a.miss.is_none()
            || a.miss != a.monitor
            || a.waiting.is_some()
            || state.returned.is_some()
            || frame.result.is_some() != matches!(op, Op::Result(_))
        {
            return Err(Bad);
        }
        let catalog = ctx.loader.providers.as_ref().ok_or(Bad)?;
        match op {
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if field == xml.field => {
                let item = state.resolved_info(frame.get(receiver)?)?;
                if catalog.resolve_paths(&a.authority, 0x80)? != item {
                    return Err(Error::Changed);
                }
                frame.put(dst, state.allocate(Object::Bundle(item))?);
            }
            Op::Label(dst, text)
                if text == xml.key && start.text(text)? == crate::providers::FILE_PATHS =>
            {
                frame.put(dst, Value::String(text));
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(parser.manager) && frame.get(args[0])? == Value::Application => {
                frame.result = Some(Value::PackageManager);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 3,
                args,
            } if id == usize::from(xml.load)
                && frame.get(args[1])? == Value::PackageManager
                && frame.get(args[2])? == Value::String(xml.key) =>
            {
                let item = state.resolved_info(frame.get(args[0])?)?;
                if self.provider_xml.is_some()
                    || !state
                        .objects
                        .iter()
                        .any(|o| matches!(o,Object::Bundle(r) if *r==item))
                {
                    return Err(Bad);
                }
                let catalog: &'a crate::providers::Catalog = catalog;
                let document =
                    catalog.load_xml(self.plan, &a.authority, start.text(xml.key)?, item)?;
                frame.result = Some(state.allocate(Object::XmlParser(item))?);
                events::grant_budget(&mut self.capacity, &mut self.fuel, document.roots())?;
                self.provider_xml = Some(document);
            }
            Op::Result(dst) => {
                let result = frame.result.take().ok_or(Bad)?;
                frame.put(dst, result);
            }
            Op::Return(Some(r)) => {
                let value = frame.get(r)?;
                state.require_parser(value)?;
                self.provider_xml.as_ref().ok_or(Bad)?;
                state.returned = Some(value);
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_metadata_native_branch_must_account_for_the_alignment_nop() {
        let mut ops = vec![Op::Return(None); 10];
        ops[6] = Op::Nop;
        for (condition, value, site_number, cost) in [
            (0, Value::Object(3), 2, 2),
            (1, Value::Object(3), 7, 3),
            (0, Value::Int(0), 7, 3),
            (1, Value::Int(0), 2, 2),
        ] {
            for ip in 0..=10 {
                for charged in 0..=4 {
                    assert_eq!(
                        site(&ops, condition, value, 1, 6, ip, charged),
                        ip == site_number && charged == cost
                    );
                }
            }
        }
        assert!(!site(&ops, 1, Value::Int(1), 1, 6, 7, 3));
        assert!(!site(&ops, 1, Value::Object(3), 1, 10, 10, 2));
    }

    #[test]
    fn provider_metadata_only_returns_a_parser_for_the_same_resolved_info() {
        let mut state = State::default();
        let info = state.allocate(Object::ResolvedInfo(7)).unwrap();
        let wrong = state.allocate(Object::XmlParser(8)).unwrap();
        let bundle = state.allocate(Object::Bundle(7)).unwrap();
        let parser = state.allocate(Object::XmlParser(7)).unwrap();
        for invalid in [
            info,
            wrong,
            bundle,
            Value::Int(0),
            Value::PackageManager,
            Value::ProviderInfo,
        ] {
            assert!(state.require_parser(invalid).is_err());
        }
        assert_eq!(state.resolved_info(info), Ok(7));
        assert!(state.resolved_info(parser).is_err());
        assert_eq!(state.require_parser(parser), Ok(()));
        let fresh = State::default();
        assert!(fresh.require_parser(parser).is_err());
    }
}
