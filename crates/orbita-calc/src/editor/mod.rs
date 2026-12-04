//! Bounded expression entry shared by future keyboard, button, and paste adapters.

use crate::{CalcError, Decimal, evaluate, evaluate_decimal};

/// Maximum number of ASCII bytes in a calculator expression.
pub const EXPRESSION_CAPACITY: usize = 128;

/// Why an edit was rejected before it reached the arithmetic engine.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditError {
    /// The edit contains a byte that cannot appear in a standard-mode expression.
    UnsupportedInput,
    /// The edit would exceed [`EXPRESSION_CAPACITY`].
    Full,
}

/// A fixed-capacity calculator expression and its last submitted result.
#[derive(Clone)]
pub struct Editor {
    bytes: [u8; EXPRESSION_CAPACITY],
    len: usize,
    result: Option<Result<i64, CalcError>>,
    decimal: Option<Result<Decimal, CalcError>>,
}

impl Editor {
    /// Returns an empty editor with no submitted result.
    pub const fn new() -> Self {
        Self {
            bytes: [0; EXPRESSION_CAPACITY],
            len: 0,
            result: None,
            decimal: None,
        }
    }

    /// Returns the current ASCII expression as a borrowed string.
    pub fn expression(&self) -> &str {
        // All mutations only write ASCII, so the prefix is always valid UTF-8.
        core::str::from_utf8(&self.bytes[..self.len]).expect("editor accepts only ASCII")
    }

    /// Returns the last submission result, or `None` after a successful edit.
    pub const fn result(&self) -> Option<Result<i64, CalcError>> {
        self.result
    }

    /// Appends the borrowed `input` as one atomic edit. An empty input is a no-op.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::Full`] for an over-capacity string or
    /// [`EditError::UnsupportedInput`] for bytes outside the standard-mode alphabet.
    /// Neither error changes the expression or the previous result.
    ///
    /// # Examples
    ///
    /// ```
    /// use orbita_calc::editor::Editor;
    /// let mut editor = Editor::new();
    /// editor.append("18 / ").unwrap();
    /// editor.append("3").unwrap();
    /// assert_eq!(editor.submit(), Ok(6));
    /// ```
    pub fn append(&mut self, input: &str) -> Result<(), EditError> {
        if input.is_empty() {
            return Ok(());
        }
        if input.len() > EXPRESSION_CAPACITY - self.len {
            return Err(EditError::Full);
        }
        if !input.bytes().all(is_expression_byte) {
            return Err(EditError::UnsupportedInput);
        }
        let end = self.len + input.len();
        self.bytes[self.len..end].copy_from_slice(input.as_bytes());
        self.len = end;
        self.result = None;
        self.decimal = None;
        Ok(())
    }

    /// Removes the last ASCII input byte and clears its result when present.
    /// Returns whether a byte was removed.
    pub fn backspace(&mut self) -> bool {
        if self.len == 0 {
            return false;
        }
        self.len -= 1;
        self.result = None;
        self.decimal = None;
        true
    }

    /// Clears the expression and any previous result.
    pub fn clear(&mut self) {
        self.len = 0;
        self.result = None;
        self.decimal = None;
    }

    /// Evaluates the current expression and keeps the result for rendering.
    ///
    /// # Errors
    ///
    /// Returns the engine's [`CalcError`] without discarding the expression.
    pub fn submit(&mut self) -> Result<i64, CalcError> {
        let result = evaluate(self.expression());
        self.result = Some(result);
        self.decimal = None;
        result
    }

    /// Returns the last decimal submission, or None when edited or unsubmitted.
    pub const fn decimal_result(&self) -> Option<Result<Decimal, CalcError>> {
        self.decimal
    }

    /// Evaluates the current mixed-separator expression and stores its decimal result.
    ///
    /// # Errors
    /// Returns the engine error without discarding the entered expression.
    pub fn submit_decimal(&mut self) -> Result<Decimal, CalcError> {
        let result = evaluate_decimal(self.expression());
        self.decimal = Some(result);
        self.result = None;
        result
    }
}

impl Default for Editor {
    /// Returns an empty editor, equivalent to [`Editor::new`].
    fn default() -> Self {
        Self::new()
    }
}

/// Returns whether one input byte belongs to the engine's expression alphabet.
fn is_expression_byte(byte: u8) -> bool {
    byte.is_ascii_digit()
        || byte.is_ascii_whitespace()
        || matches!(byte, b'+' | b'-' | b'*' | b'/' | b'(' | b')' | b'.' | b',')
}

#[cfg(test)]
mod tests;
