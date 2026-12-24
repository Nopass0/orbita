//! Inflation schema for TextView, Button and LinearLayout. Layout XML
//! can never install a listener, instantiate code or access shell actions.
use super::*;
use xml::{Attrs, Value, Visitor};

const MAX_COLUMNS: usize = 6;

pub(super) fn read(bytes: &[u8], res: &mut Resources, ids: &BTreeSet<u32>) -> Result<Vec<Item>> {
    let mut tree = Tree {
        res,
        ids,
        items: Vec::new(),
        stack: Vec::new(),
    };
    xml::walk(bytes, &mut tree)?;
    if tree.items.is_empty()
        || tree.items.iter().enumerate().any(|(index, item)| {
            item.kind.container() && !tree.items.iter().any(|child| child.parent == Some(index))
        })
    {
        return Err(Bad);
    }
    Ok(tree.items)
}

struct Tree<'a> {
    res: &'a mut Resources,
    ids: &'a BTreeSet<u32>,
    items: Vec<Item>,
    stack: Vec<usize>,
}

impl Visitor for Tree<'_> {
    fn enter(&mut self, _: &str, tag: &str, attrs: Attrs<'_>, depth: usize) -> Result<()> {
        if self.items.len() >= MAX_NODES || depth > 2 {
            return Err(Error::Limit);
        }
        let kind = match tag {
            "TextView" | "android.widget.TextView" => Node::Text,
            "Button" | "android.widget.Button" => Node::Button,
            "LinearLayout" | "android.widget.LinearLayout" => {
                match attrs.number("orientation").unwrap_or(0) {
                    0 => Node::Row,
                    1 => Node::Column,
                    _ => return Err(Bad),
                }
            }
            _ => return Err(Bad),
        };
        let parent = self.stack.last().copied();
        let row = match parent.map(|index| self.items[index].kind) {
            None => false,
            Some(Node::Column) if kind != Node::Column => false,
            Some(Node::Row) if !kind.container() => {
                if self
                    .items
                    .iter()
                    .filter(|item| item.parent == parent)
                    .count()
                    >= MAX_COLUMNS
                {
                    return Err(Error::Limit);
                }
                true
            }
            _ => return Err(Bad),
        };
        if attrs.0.keys().any(|name| {
            !matches!(
                *name,
                "id" | "layout_width"
                    | "layout_height"
                    | "layout_weight"
                    | "padding"
                    | "enabled"
                    | "gravity"
                    | "orientation"
                    | "text"
                    | "textSize"
            )
        }) {
            return Err(Bad);
        }
        let id = match attrs.0.get("id") {
            Some(Value::Reference(id))
                if self.ids.contains(id) && self.items.iter().all(|item| item.id != *id as i32) =>
            {
                *id as i32
            }
            None => -1,
            _ => return Err(Bad),
        };
        // Only equal-weight horizontal cells and vertical rows are supported.
        if row {
            let weight = match attrs.0.get("layout_weight") {
                Some(Value::Float(v)) => f32::from_bits(*v),
                Some(Value::Integer(v)) => *v as f32,
                _ => return Err(Bad),
            };
            if weight != 1. || dimension(&attrs, "layout_width", 1)? != Some(0.) {
                return Err(Bad);
            }
        } else if attrs.0.contains_key("layout_weight")
            || !matches!(
                attrs.number("layout_width"),
                Some(0xffff_ffff | 0xffff_fffe)
            )
        {
            return Err(Bad);
        }
        if !matches!(
            attrs.number("layout_height"),
            Some(0xffff_ffff | 0xffff_fffe)
        ) {
            return Err(Bad);
        }
        let text = match attrs.0.get("text") {
            Some(Value::Reference(n)) => Some(self.res.reference(*n)?),
            Some(Value::String(s)) => Some(self.res.literal(s)?),
            None => None,
            _ => return Err(Bad),
        };
        let size = dimension(&attrs, "textSize", 2)?.map(|v| v.clamp(10., 42.));
        let padding = dimension(&attrs, "padding", 1)?
            .unwrap_or(0.)
            .clamp(0., 40.) as u16;
        if (kind.container() && (text.is_some() || size.is_some() || (depth > 0 && padding > 0)))
            || (!kind.container() && attrs.0.contains_key("orientation"))
        {
            return Err(Bad);
        }
        let centered = attrs
            .number("gravity")
            .map_or(kind == Node::Button, |g| g & 7 == 1);
        self.stack.push(self.items.len());
        self.items.push(Item {
            kind,
            parent,
            id,
            text,
            size,
            centered,
            enabled: attrs.yes("enabled"),
            padding: [padding; 4],
        });
        Ok(())
    }
    fn leave(&mut self, _: &str, _: usize) {
        self.stack.pop();
    }
}

// Android TypedValue complex dimensions, positive dp/sp. Pixel density
// is modeled by the shell's own logical scale.
fn dimension(attrs: &Attrs<'_>, name: &str, unit: u32) -> Result<Option<f32>> {
    match attrs.0.get(name) {
        Some(Value::Dimension(raw)) if raw & 0xcf == unit => {
            let mantissa = (*raw as i32) >> 8;
            let shift = [0, 7, 15, 23][((raw >> 4) & 3) as usize];
            if mantissa < 0 {
                return Err(Bad);
            }
            Ok(Some(mantissa as f32 / (1u32 << shift) as f32))
        }
        None => Ok(None),
        _ => Err(Bad),
    }
}
