//! Desktop views for native applications launched with `bg`.
use crate::abi::{call, nr};
use alloc::vec::Vec;

/// Registered names are the only actions selectable from markup.
pub struct View<'a> {
    actions: &'a [&'a str],
}

fn field(packet: &mut Vec<u8>, bytes: &[u8]) {
    packet.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    packet.extend_from_slice(bytes);
}

impl<'a> View<'a> {
    /// Publish a layout, stylesheet and named RGB PNG resources as one update.
    /// Invalid updates leave the last accepted view intact.
    pub fn show(title: &str, layout: &str, css: &str, actions: &'a [&'a str],
                images: &[(&str, &[u8])]) -> Option<Self> {
        let mut packet = Vec::from(*b"OV01");
        for s in [title, layout, css] { field(&mut packet, s.as_bytes()); }
        packet.push(u8::try_from(actions.len()).ok()?);
        for name in actions { field(&mut packet, name.as_bytes()); }
        for (name, png) in images {
            field(&mut packet, name.as_bytes());
            field(&mut packet, png);
        }
        let ok = call(nr::VIEW_SHOW, packet.as_ptr() as u64, packet.len() as u64, 0, 0);
        (ok == 0).then_some(Self { actions })
    }

    /// Wait for a registered action or return None on window close.
    pub fn next_action(&self) -> Option<&'a str> {
        loop {
            let event = call(nr::VIEW_EVENT, 0, 0, 0, 0);
            if event != 0 { return self.actions.get((event - 1) as usize).copied(); }
        }
    }

    /// Replace label content without parsing the design or decoding images.
    pub fn text(&self, id: &str, value: &str) -> bool {
        call(nr::VIEW_TEXT, id.as_ptr() as u64, id.len() as u64,
            value.as_ptr() as u64, value.len() as u64) == 0
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn field_lengths_count_utf8_bytes() {
        let mut data = alloc::vec::Vec::new();
        super::field(&mut data, "Я".as_bytes());
        assert_eq!(data, [2, 0, 0, 0, 208, 175]);
    }
}
