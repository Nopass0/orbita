//! Line indices are valid for one layout only. Rebuilding them after
//! parking must not send a reader back to the first match.
use super::Find;
use alloc::vec::Vec;

impl Find {
    pub(in crate::apps::browser) fn discard_indices(&mut self) {
        self.matches = Vec::new();
        self.restoring = true;
    }

    /// Return whether the caller should scroll to the selected fragment.
    /// A changed query and an explicit arrow take precedence over restoring.
    pub(super) fn update<'a>(
        &mut self,
        changed: bool,
        advance: Option<bool>,
        fragments: impl Iterator<Item = &'a str>,
    ) -> bool {
        let restoring = core::mem::take(&mut self.restoring);
        let reset = self.query != self.edit.text || (changed && !restoring);
        if reset || restoring {
            self.query.clone_from(&self.edit.text);
            self.matches.clear();
            let needle = self.query.to_lowercase();
            if !needle.is_empty() {
                for (i, text) in fragments.enumerate() {
                    if text.to_lowercase().contains(&needle) {
                        self.matches.push(i);
                    }
                }
            }
            self.selected = if reset {
                0
            } else {
                self.selected.min(self.matches.len().saturating_sub(1))
            };
        }
        if !reset
            && let Some(forward) = advance
            && !self.matches.is_empty()
        {
            let n = self.matches.len();
            self.selected = (self.selected + if forward { 1 } else { n - 1 }) % n;
        }
        reset || advance.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selected() -> Find {
        let mut find = Find::default();
        find.edit.text = "вода".into();
        let lines = ["Вода", "Огонь", "ВОДА", "вода"];
        assert!(find.update(false, None, lines.into_iter()));
        assert!(find.update(false, Some(true), core::iter::empty()));
        assert_eq!(find.matches[find.selected], 2);
        find.discard_indices();
        assert_eq!(find.matches.capacity(), 0);
        find
    }

    #[test]
    fn waking_reindexes_but_keeps_selected_ordinal_and_scroll() {
        let mut find = selected();
        assert!(!find.update(true, None, ["водА", "вода", "вода"].into_iter()));
        assert_eq!(find.matches[find.selected], 1);
        assert!(!find.update(false, None, core::iter::empty()));
        assert_eq!(find.matches.len(), 3);
        assert!(find.update(false, Some(false), core::iter::empty()));
        assert_eq!(find.selected, 0);
    }

    #[test]
    fn waking_honours_new_queries_arrows_and_fewer_matches() {
        let mut find = selected();
        assert!(!find.update(true, None, ["вода"].into_iter()));
        assert_eq!(find.selected, 0);
        find.discard_indices();
        assert!(!find.update(true, None, core::iter::empty()));
        assert!(find.matches.is_empty());
        assert_eq!(find.selected, 0);
        find.discard_indices();
        find.edit.text = "снег".into();
        let lines = ["вода", "снег", "снег"];
        assert!(find.update(true, None, lines.into_iter()));
        assert_eq!(find.matches[find.selected], 1);
        find.discard_indices();
        assert!(find.update(true, Some(false), lines.into_iter()));
        assert_eq!(find.matches[find.selected], 2);
    }
}
