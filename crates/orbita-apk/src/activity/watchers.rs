//! TextWatcher callbacks receive one accepted edit in the foreground. The
//! original state remains intact if any callback exceeds a limit. Offsets
//! describe the changed text in Android's UTF-16 code units.
use super::*;

fn units(s: &str) -> i32 {
    s.encode_utf16().count() as i32
}

fn change_range(old: &str, new: &str) -> (i32, i32, i32) {
    let mut head = 0;
    for (a, b) in old.chars().zip(new.chars()) {
        if a != b {
            break;
        }
        head += a.len_utf8();
    }
    let mut tail = 0;
    for (a, b) in old[head..].chars().rev().zip(new[head..].chars().rev()) {
        if a != b {
            break;
        }
        tail += a.len_utf8();
    }
    (
        units(&old[..head]),
        units(&old[head..old.len() - tail]),
        units(&new[head..new.len() - tail]),
    )
}

impl State {
    pub(super) fn change_text(
        &mut self,
        p: &Program,
        i: usize,
        text: &str,
        filter: bool,
    ) -> Result<()> {
        let field = self.object(i)?;
        if !field.enabled || !field.kind.editable() || !input::valid(text, field.max_units) {
            return Err(Bad);
        }
        let old = field.text.text(p, self)?;
        let callbacks = if field.watcher && old != text {
            Some(self.screen.watcher.ok_or(Bad)?)
        } else {
            None
        };
        let (start, removed, added) = change_range(&old, text);
        let mut budget = Budget::new(self)?;
        budget.watching = true;
        // All three phases share this per-keystroke budget. Expensive
        // navigation, preferences, clipboard and other effects are unavailable.
        budget.steps = 1024;
        budget.text_bytes = 16 * 1024;
        let args = |before, after| {
            [
                Value::This,
                Value::Editable(i),
                Value::Int(start),
                Value::Int(before),
                Value::Int(after),
            ]
        };
        if let Some([before, _, _]) = callbacks {
            self.run(
                p,
                Frame::new(p, before, &args(removed, added))?,
                &mut budget,
            )?;
        }
        let value = self.keep_text(text, &mut budget.live)?;
        self.objects[i].text = value;
        if let Some([_, changed, after]) = callbacks {
            self.run(
                p,
                Frame::new(p, changed, &args(removed, added))?,
                &mut budget,
            )?;
            self.run(
                p,
                Frame::new(p, after, &[Value::This, Value::Editable(i)])?,
                &mut budget,
            )?;
            if self.object(i)?.text != value {
                return Err(Bad);
            }
        }
        self.close_pickers();
        let field = self.object(i)?;
        if !filter || field.kind != Node::Auto || units(text) < i32::from(field.picker.threshold) {
            return Ok(());
        }
        let prefix = text.to_lowercase();
        let mut shown = false;
        for n in 0..field.children.len() {
            let row = self.objects[i].children[n];
            let text = self.object(row)?.text.string_ref(p, self)?;
            let matched = matches_word(&text, &prefix);
            self.objects[row].filtered = !matched;
            shown |= matched;
        }
        self.objects[i].expanded = shown;
        Ok(())
    }
}

fn matches_word(text: &str, prefix: &str) -> bool {
    let folded = text.to_lowercase();
    folded.starts_with(prefix) || folded.split(' ').any(|word| word.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_edit_offsets_use_utf16_and_never_split_an_emoji() {
        assert_eq!(change_range("A🌏route", "A⭐route"), (1, 2, 1));
        assert_eq!(change_range("A🌏b", "A🌏orb"), (3, 0, 2));
        assert_eq!(change_range("AA", "A"), (1, 1, 0));
        assert_eq!(change_range("🌏", "🌐"), (0, 2, 2));
        assert!(matches_word("Санкт Петербург", "пет"));
        assert!(matches_word("New York", "new y"));
        assert!(!matches_word("New York", "ork"));
    }
}
