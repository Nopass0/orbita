//! Linear, literal search shared by the editor and terminal. One input
//! character maps to one search character, so hit columns stay in the
//! original text even if the number of UTF-8 bytes changes.
use alloc::{vec, vec::Vec};

pub(super) const LIMIT: usize = 16_384;

pub(super) struct Literal {
    case: bool,
    pattern: Vec<char>,
    back: Vec<usize>,
}

fn fold(ch: char, case: bool) -> char {
    if case {
        ch
    } else {
        ch.to_lowercase().next().unwrap_or(ch)
    }
}

impl Literal {
    pub fn new(text: &str, case: bool) -> Self {
        let pattern: Vec<_> = text.chars().map(|ch| fold(ch, case)).collect();
        let mut result = Self {
            case,
            back: vec![0; pattern.len()],
            pattern,
        };
        for i in 1..result.len() {
            result.back[i] = result.advance(result.back[i - 1], result.pattern[i]);
        }
        result
    }

    fn advance(&self, mut at: usize, ch: char) -> usize {
        while at > 0 && self.pattern[at] != ch {
            at = self.back[at - 1];
        }
        at + usize::from(self.pattern[at] == ch)
    }

    pub fn len(&self) -> usize {
        self.pattern.len()
    }

    /// Append non-overlapping occurrences. Returns false on the first
    /// match that would exceed the bound, never a partial position.
    pub fn collect(
        &self,
        line: usize,
        text: impl Iterator<Item = char>,
        hits: &mut Vec<(usize, usize)>,
    ) -> bool {
        if self.len() == 0 {
            return true;
        }
        let mut count = 0;
        for (i, ch) in text.enumerate() {
            count = self.advance(count, fold(ch, self.case));
            if count == self.len() {
                if hits.len() >= LIMIT {
                    return false;
                }
                hits.push((line, i + 1 - count));
                count = 0;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_matches_keep_the_original_columns_without_overlaps() {
        let mut hits = Vec::new();
        assert!(Literal::new("σΣ", false).collect(3, "xσΣΣΣσ".chars(), &mut hits));
        assert_eq!(hits, [(3, 1), (3, 3)]);
        assert!(Literal::new("aaaab", true).collect(5, "aaaaabaaaab".chars(), &mut hits));
        assert_eq!(&hits[2..], [(5, 1), (5, 6)]);
    }
}
