//! ListActivity's read-only ArrayAdapter. A row can only refer to a string
//! from this DEX. The host and any other installed applications are absent.
use super::*;

const SIMPLE_LIST_ITEM_1: i32 = 0x0109_0003;

impl Program {
    pub(super) fn words(&self, array: Value) -> Result<&[u16]> {
        let Value::Strings(slot) = array else {
            return Err(Bad);
        };
        self.arrays
            .get(usize::from(slot))
            .map(Vec::as_slice)
            .ok_or(Bad)
    }

    pub(super) fn word(&self, array: Value, index: Value) -> Result<Value> {
        let pos = usize::try_from(index.int()?).map_err(|_| Bad)?;
        let label = self.words(array)?.get(pos).copied().ok_or(Bad)?;
        Ok(Value::String(label))
    }
}

impl Budget {
    pub(super) fn allocate_adapter(&mut self) -> Result<Value> {
        if self.adapters.len() >= 4 {
            return Err(Error::Budget);
        }
        let slot = self.adapters.len() as u8;
        self.adapters.push(None);
        Ok(Value::Adapter(slot))
    }

    pub(super) fn adapter(
        &mut self,
        state: &mut State,
        p: &Program,
        call: Call,
        args: &[Value],
    ) -> Result<()> {
        if !state.screen.list_activity || !state.created {
            return Err(Error::Framework);
        }
        match (call, args) {
            (
                Call::AdapterInit,
                [
                    Value::Adapter(i),
                    Value::This,
                    Value::Int(SIMPLE_LIST_ITEM_1),
                    Value::Strings(key),
                ],
            ) => {
                let slot = self.adapters.get_mut(usize::from(*i)).ok_or(Bad)?;
                if slot.is_some() {
                    return Err(Bad);
                }
                p.words(Value::Strings(*key))?;
                *slot = Some(*key);
                Ok(())
            }
            (Call::SetAdapter, [Value::This, Value::Adapter(i)]) => {
                let key = self
                    .adapters
                    .get(usize::from(*i))
                    .and_then(|k| *k)
                    .ok_or(Bad)?;
                state.bind_list(p.words(Value::Strings(key))?)
            }
            _ => Err(Error::Framework),
        }
    }
}

impl State {
    fn bind_list(&mut self, words: &[u16]) -> Result<()> {
        let list_id = crate::dex::ANDROID_LIST as i32;
        if self.content.is_none() {
            if self.objects.len() >= NODES {
                return Err(Error::Budget);
            }
            let mut list = Object::new(Node::List);
            list.id = list_id;
            list.ready = true;
            self.content = Some(self.objects.len());
            self.objects.push(list);
        }
        let target = self.find(list_id)?.object()?;
        let list = self.object(target)?;
        if list.kind != Node::List || !list.children.is_empty() || words.is_empty() {
            return Err(Bad);
        }
        if words.len() > NODES - self.objects.len() {
            return Err(Error::Budget);
        }
        for (position, &label) in words.iter().enumerate() {
            let mut child = Object::new(Node::Text);
            child.ready = true;
            child.text = Value::String(label);
            child.list_item = Some((target, position as u8));
            let index = self.objects.len();
            self.objects[target].children.push(index);
            self.objects.push(child);
        }
        Ok(())
    }

    pub(super) fn list_click(&mut self, p: &Program, item: usize) -> Result<Option<Frame>> {
        let Some((list, position)) = self.object(item)?.list_item else {
            return Ok(None);
        };
        let parent = self.object(list)?;
        if !parent.enabled || parent.children.get(usize::from(position)) != Some(&item) {
            return Err(Bad);
        }
        let method = self.screen.list_click.ok_or(Bad)?;
        let mut frame = Frame::new(
            p,
            method,
            &[
                Value::This,
                Value::Object(list),
                Value::Object(item),
                Value::Int(i32::from(position)),
                Value::Int(0),
                Value::Int(0),
            ],
        )?;
        // The trailing DEX register pair is a Java long. Its words are
        // intentionally unreadable as ints/references. An unsupported read
        // fails transactionally instead of exposing a fabricated row ID.
        let end = usize::from(p.methods[method].as_ref().ok_or(Bad)?.registers);
        frame.regs[end - 2..end].fill(None);
        for i in 0..self.objects[list].children.len() {
            let child = self.objects[list].children[i];
            self.objects.get_mut(child).ok_or(Bad)?.checked = child == item;
        }
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Only the locally authored fixture is run in host tests.
    fn transit(tag: &str) -> Activity {
        let pkg =
            crate::Package::inspect(include_bytes!("../../tests/transit/Transit.apk").to_vec())
                .unwrap()
                .with_language(tag);
        assert_eq!(pkg.compatible(), Ok(()));
        assert_eq!(
            pkg.info().label,
            if tag == "ru" {
                "Маршрут"
            } else {
                "Transit"
            }
        );
        pkg.launch().unwrap()
    }

    #[test]
    fn list_position_and_identity_survive_selection_and_language_fallback() {
        let mut app = transit("ru");
        assert_eq!(app.views().len(), 31);
        assert_eq!(app.views()[0].text, "Выберите остановку");
        assert_eq!(app.views()[1].text, "Marina");
        assert!(
            app.views()[1..]
                .iter()
                .all(|v| v.kind == Widget::ListRow && v.interactive)
        );
        assert_eq!(app.click(0), Err(Bad));
        assert_eq!(app.click(31), Err(Bad));
        let last = app.views()[30].identity();
        app.click(30).unwrap();
        assert_eq!(app.views()[0].text, "№ 30 · Lighthouse");
        assert!(app.views()[30].checked);
        app.click(1).unwrap();
        assert_eq!(app.views()[0].text, "№ 1 · Marina");
        assert!(app.views()[1].checked && !app.views()[30].checked);
        assert_eq!(app.views()[30].identity(), last);
        let mut other = transit("fr");
        assert_eq!(other.views()[0].text, "Choose a stop");
        other.click(20).unwrap();
        assert_eq!(other.views()[0].text, "20 · Fraser Street");
    }

    #[test]
    fn list_read_errors_and_invalid_callbacks_rollback_the_selection() {
        let mut app = transit("");
        assert_eq!(
            app.program.word(Value::Strings(0), Value::Int(-1)).err(),
            Some(Bad)
        );
        assert_eq!(
            app.program.word(Value::Strings(0), Value::Int(30)).err(),
            Some(Bad)
        );
        assert_eq!(
            app.program.word(Value::Array(0), Value::Int(1)).err(),
            Some(Bad)
        );
        app.click(3).unwrap();
        let before = app.views().to_vec();
        let k = app.state.screen.list_click.unwrap();
        let method = app.program.methods[k].as_mut().unwrap();
        // Reading half a long as an int must fail, even if the callback
        // already displayed a new destination earlier in this event.
        let n = method.ops.len();
        method.ops.insert(n - 1, Op::Move(0, method.registers - 1));
        assert_eq!(app.click(4), Err(Bad));
        assert_eq!(app.views(), before);
    }

    #[test]
    fn adapter_constructor_and_binding_have_no_implicit_permissions() {
        let mut app = transit("");
        let p = &app.program;
        let mut b = Budget::new(&app.state).unwrap();
        let obj = b.allocate_adapter().unwrap();
        let set = [Value::This, obj];
        assert_eq!(
            b.adapter(&mut app.state, p, Call::SetAdapter, &set),
            Err(Bad)
        );
        let mut args = [obj, Value::This, Value::Int(0), Value::Strings(0)];
        assert_eq!(
            b.adapter(&mut app.state, p, Call::AdapterInit, &args),
            Err(Error::Framework)
        );
        args[2] = Value::Int(SIMPLE_LIST_ITEM_1);
        b.adapter(&mut app.state, p, Call::AdapterInit, &args)
            .unwrap();
        assert_eq!(
            b.adapter(&mut app.state, p, Call::AdapterInit, &args),
            Err(Bad)
        );
        assert_eq!(
            b.adapter(&mut app.state, p, Call::SetAdapter, &set),
            Err(Bad)
        );
        for _ in 1..4 {
            b.allocate_adapter().unwrap();
        }
        assert_eq!(b.allocate_adapter().err(), Some(Error::Budget));
    }
}
