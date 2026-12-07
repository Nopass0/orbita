//! Stock order for the keypad fixture. The action registry remains in controls.

/// Number of controls in both layout modes.
pub(super) const COUNT: u16 = 24;

/// One symbolic label associated with an exact calculator action.
pub(super) struct Key {
    pub(super) id: &'static str,
    pub(super) label: &'static str,
}

/// Pairs contain either a displayed key symbol or a named-action label key.
pub(super) const KEYS: [Key; COUNT as usize] = {
    macro_rules! key {
        ($id:literal, $label:literal) => {
            Key { id: concat!("calculator.", $id), label: $label }
        };
    }
    [
        key!("clear", "clear"), key!("backspace", "backspace"),
        key!("group.open", "("), key!("group.close", ")"),
        key!("digit.7", "7"), key!("digit.8", "8"), key!("digit.9", "9"), key!("divide", "÷"),
        key!("digit.4", "4"), key!("digit.5", "5"), key!("digit.6", "6"), key!("multiply", "×"),
        key!("digit.1", "1"), key!("digit.2", "2"), key!("digit.3", "3"), key!("subtract", "−"),
        key!("decimal.comma", ","), key!("digit.0", "0"), key!("decimal.point", "."), key!("add", "+"),
        key!("history.older", "older"), key!("history.newer", "newer"),
        key!("copy", "copy"), key!("submit", "="),
    ]
};
