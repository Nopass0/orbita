//! Native context menus share the window's [typed bindings](super::Window::bindings).
//! Put `data-menu="tools"` immediately after an element's ID for secondary
//! click or Shift+F10. A `data-popup="tools"` button also opens on activation.
//! Every item is a regular registered action. Opening or dismissing the menu
//! never sends an action or grants access to desktop commands.
//!
//! ```no_run
//! use orbita_sdk::view::{Event, Window};
//! #[derive(Clone, Copy)]
//! enum Action { Clear }
//! let html = r#"<p id="value" data-menu="tools">12</p>
//! <menu id="tools">
//!   <button id="clear" icon="i-minus">Clear</button>
//! </menu>"#;
//! Window::new("Count", html, "#tools { width: 208px; }")
//!     .bindings(&[("clear", Action::Clear)])
//!     .run(|event, ui| {
//!         if let Event::Action(Action::Clear) = event { ui.text("value", "0"); }
//!     })?;
//! # Ok::<(), orbita_sdk::view::ViewError>(())
//! ```

/// Maximum number of actions in a single menu.
pub const MAX_ITEMS: usize = 8;

/// A reference to a named menu, borrowed from an element's markup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger<'a> {
    /// Secondary click or Shift+F10. Primary activation is unchanged.
    Context(&'a str),
    /// A dedicated button whose primary action is to open the menu.
    Popup(&'a str),
}

impl<'a> Trigger<'a> {
    /// Read the optional first attribute following `id`, returning the rest
    /// unchanged for the element parser. Malformed references are rejected.
    pub fn parse(attrs: &'a str) -> Option<(Option<Self>, &'a str)> {
        let (rest, popup) = if let Some(rest) = attrs.strip_prefix(" data-menu=\"") {
            (rest, false)
        } else if let Some(rest) = attrs.strip_prefix(" data-popup=\"") {
            (rest, true)
        } else {
            return Some((None, attrs));
        };
        let (id, tail) = rest.split_once('"')?;
        if !(1..=48).contains(&id.len())
            || !id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return None;
        }
        let trigger = if popup { Self::Popup(id) } else { Self::Context(id) };
        Some((Some(trigger), tail))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_preserve_remaining_attributes_and_distinguish_clicks() {
        assert_eq!(Trigger::parse(" data-menu=\"edit-1\" src=\"art\">"),
            Some((Some(Trigger::Context("edit-1")), " src=\"art\">")));
        assert_eq!(Trigger::parse(" data-popup=\"tools\">"),
            Some((Some(Trigger::Popup("tools")), ">")));
        assert_eq!(Trigger::parse(" data-action=\"go\">"), Some((None, " data-action=\"go\">")));
        for attrs in [" data-menu=\"\"", " data-menu=\"a.b\"", " data-popup=\"bad", " data-menu=\"x y\""] {
            assert_eq!(Trigger::parse(attrs), None);
        }
    }
}
