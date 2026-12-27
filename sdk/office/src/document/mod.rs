//! Paragraphs with editable character runs and DOCX I/O.
mod word;
use crate::{Error, Result};

/// Maximum editable paragraphs in a document.
pub const MAX_PARAGRAPHS: usize = 1024;
/// Maximum UTF-8 bytes in the document's text.
pub const MAX_TEXT: usize = 64 * 1024;
/// Maximum formatting boundaries across the document.
pub const MAX_RUNS: usize = 1536;

/// Paragraph style, independent from the font chosen to present it.
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub enum Role {
    /// Normal text.
    #[default]
    Body,
    /// Document title.
    Title,
    /// First-level heading.
    Heading,
    /// Quotation.
    Quote,
}

/// Horizontal text alignment.
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub enum Align {
    /// Start at the left margin.
    #[default]
    Left,
    /// Center the line on the page.
    Center,
    /// End at the right margin.
    Right,
    /// Justify a paragraph.
    Justify,
}

/// Character formatting explicitly applied to a run.
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub struct Face {
    /// Bold emphasis.
    pub bold: bool,
    /// Italic emphasis.
    pub italic: bool,
    /// Single underline.
    pub underline: bool,
    /// RGB in the low 24 bits. None inherits the document theme.
    pub color: Option<u32>,
    /// Font size in half-points. None inherits the style.
    pub size: Option<u16>,
}

/// Consecutive characters with one set of formatting properties.
#[derive(Debug, Default, PartialEq, Eq, Clone)]
pub struct Run {
    /// Plain content, including tabs and manual line breaks.
    pub text: String,
    /// Character formatting.
    pub face: Face,
}

/// An editable paragraph. Offsets in the editing API are Unicode scalar
/// positions. Run boundaries never divide a UTF-8 sequence.
#[derive(Debug, Default, PartialEq, Eq, Clone)]
pub struct Paragraph {
    /// Semantic style.
    pub role: Role,
    /// Horizontal alignment.
    pub align: Align,
    /// Contiguous runs, excluding the paragraph separator.
    pub runs: Vec<Run>,
}

impl Paragraph {
    /// Construct a single plain paragraph.
    pub fn plain(text: &str) -> Self {
        let mut p = Self::default();
        p.push(text, Face::default());
        p
    }

    /// Plain text including line breaks.
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }

    /// Length in Unicode scalar values.
    pub fn len(&self) -> usize {
        self.runs.iter().map(|r| r.text.chars().count()).sum()
    }

    /// Whether there are no visible characters or manual breaks.
    pub fn is_empty(&self) -> bool {
        self.runs.iter().all(|r| r.text.is_empty())
    }

    /// Append text, merging compatible adjacent runs.
    pub fn push(&mut self, text: &str, face: Face) {
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.runs.last_mut()
            && last.face == face
        {
            last.text.push_str(text);
        } else {
            self.runs.push(Run {
                text: text.into(),
                face,
            });
        }
    }

    /// Formatting at a character, or at the last character for an end caret.
    pub fn face_at(&self, mut at: usize) -> Face {
        for run in &self.runs {
            let count = run.text.chars().count();
            if at < count {
                return run.face;
            }
            at -= count;
        }
        self.runs.last().map(|r| r.face).unwrap_or_default()
    }

    /// Return a formatted half-open range, clamping indices to the paragraph.
    pub fn range(&self, start: usize, end: usize) -> Self {
        let mut p = Self {
            role: self.role,
            align: self.align,
            runs: vec![],
        };
        if start >= end {
            return p;
        }
        let mut offset = 0;
        for run in &self.runs {
            let count = run.text.chars().count();
            if offset >= end {
                break;
            }
            if offset + count > start {
                let from = start.saturating_sub(offset);
                let to = (end - offset).min(count);
                let byte = |char_at| {
                    run.text
                        .char_indices()
                        .nth(char_at)
                        .map_or(run.text.len(), |(i, _)| i)
                };
                p.push(&run.text[byte(from)..byte(to)], run.face);
            }
            offset += count;
        }
        p
    }

    /// Join another paragraph without copying its alignment or role.
    pub fn append(&mut self, other: &Self) {
        for run in &other.runs {
            self.push(&run.text, run.face);
        }
    }

    /// Replace the selected range. Returns the new caret position.
    pub fn replace(&mut self, start: usize, end: usize, text: &str, face: Face) -> usize {
        let start = start.min(self.len());
        let mut next = self.range(0, start);
        next.push(text, face);
        next.append(&self.range(start.max(end), usize::MAX));
        *self = next;
        start + text.chars().count()
    }

    /// Change formatting in a half-open range while retaining unmodified properties.
    pub fn format(&mut self, start: usize, end: usize, edit: impl Fn(&mut Face)) {
        if start >= end {
            return;
        }
        let mut next = self.range(0, start);
        for mut run in self.range(start, end).runs {
            edit(&mut run.face);
            next.push(&run.text, run.face);
        }
        next.append(&self.range(end, usize::MAX));
        *self = next;
    }
}

/// A flowing document in reading order.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Document {
    /// At least one paragraph, including for a new file.
    pub paragraphs: Vec<Paragraph>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            paragraphs: vec![Paragraph::default()],
        }
    }
}

impl Document {
    /// Convert text into paragraphs, preserving blank lines.
    pub fn from_text(text: &str) -> Result<Self> {
        if text.len() > MAX_TEXT || text.split('\n').count() > MAX_PARAGRAPHS {
            return Err(Error::Limit);
        }
        let doc = Self {
            paragraphs: text
                .split('\n')
                .map(|s| Paragraph::plain(s.trim_end_matches('\r')))
                .collect(),
        };
        doc.check()?;
        Ok(doc)
    }

    /// Plain text with one newline per paragraph separator.
    pub fn text(&self) -> String {
        self.paragraphs
            .iter()
            .map(Paragraph::text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Verify the editable model before accepting an edit or writing a file.
    pub fn check(&self) -> Result<()> {
        if self.paragraphs.is_empty() {
            return Err(Error::Format);
        }
        if self.paragraphs.len() > MAX_PARAGRAPHS {
            return Err(Error::Limit);
        }
        let mut bytes = self.paragraphs.len() - 1;
        let mut runs = 0;
        for p in &self.paragraphs {
            for run in &p.runs {
                bytes += run.text.len();
                runs += 1;
                if bytes > MAX_TEXT || runs > MAX_RUNS {
                    return Err(Error::Limit);
                }
                if run.face.color.is_some_and(|c| c > 0xff_ffff)
                    || run.face.size.is_some_and(|s| !(2..=1638).contains(&s))
                {
                    return Err(Error::Format);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_edits_do_not_flatten_surrounding_emphasis() {
        let mut p = Paragraph::plain("Синяя птица");
        p.format(0, 5, |f| f.bold = true);
        p.format(4, 8, |f| f.italic = true);
        assert!(p.face_at(4).bold && p.face_at(4).italic);
        assert_eq!(p.replace(6, 7, "П", Face::default()), 7);
        assert_eq!(p.text(), "Синяя Птица");
        assert!(p.face_at(7).italic);
        p.format(0, 100, |f| *f = Face::default());
        assert_eq!(p.runs.len(), 1);
    }
}
