//! Inflation schema for text, controls and equal-weight LinearLayout rows. Layout XML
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
    if let Some(i) = tree.items.iter().position(|item| item.kind == Node::List)
        && (i + 1 != tree.items.len()
            || (i > 0 && (tree.items[i].parent != Some(0) || tree.items[0].kind != Node::Column)))
    {
        return Err(Bad);
    }
    if tree.items.is_empty()
        || tree.items.iter().enumerate().any(|(index, item)| {
            item.kind.container()
                && item.kind != Node::List
                && !tree.items.iter().any(|child| child.parent == Some(index))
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
        if self.items.len() >= MAX_NODES || depth > 8 {
            return Err(Error::Limit);
        }
        let kind = match tag {
            "ListView" | "android.widget.ListView" => Node::List,
            "ScrollView" | "android.widget.ScrollView" if depth == 0 => Node::Scroll,
            "TextView" | "android.widget.TextView" => Node::Text,
            "CheckBox" | "android.widget.CheckBox" => Node::CheckBox,
            "Switch" | "android.widget.Switch" => Node::Switch,
            "EditText" | "android.widget.EditText" => Node::Edit,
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
            Some(Node::Scroll)
                if kind == Node::Column && !self.items.iter().any(|item| item.parent == parent) =>
            {
                false
            }
            Some(Node::Column) if kind != Node::Scroll => false,
            Some(Node::Row) if !kind.container() && kind != Node::Edit => {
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
            ) && !(kind == Node::Text
                && matches!(
                    *name,
                    "textAppearance" | "textColor" | "lineSpacingMultiplier"
                ))
                && !(kind.checkable() && *name == "checked")
                && !(kind == Node::Edit
                    && matches!(*name, "hint" | "singleLine" | "maxLength" | "inputType"))
        }) {
            return Err(Bad);
        }
        let id = match attrs.0.get("id") {
            Some(Value::Reference(crate::dex::ANDROID_LIST)) if kind == Node::List => {
                crate::dex::ANDROID_LIST as i32
            }
            _ if kind == Node::List => return Err(Bad),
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
        let mut label = |name| match attrs.0.get(name) {
            Some(Value::Reference(n)) => self.res.reference(*n).map(Some),
            Some(Value::String(s)) => self.res.literal(s).map(Some),
            None => Ok(None),
            _ => Err(Bad),
        };
        let text = label("text")?;
        let hint = label("hint")?;
        // A one-line, non-secret field. Passwords and unsupported input
        // modes must never fall back to a visible plain text widget.
        let max_units = if kind == Node::Edit {
            if !attrs.yes("singleLine")
                || (attrs.0.contains_key("inputType") && attrs.number("inputType") != Some(1))
            {
                return Err(Bad);
            }
            let max = match attrs.0.get("maxLength") {
                Some(Value::Integer(value))
                    if (1..=u32::from(crate::activity::MAX_UNITS)).contains(value) =>
                {
                    *value as u16
                }
                None => crate::activity::MAX_UNITS,
                _ => return Err(Bad),
            };
            if let Some(i) = text
                && self.res.text(i)?.encode_utf16().count() > usize::from(max)
            {
                return Err(Bad);
            }
            max
        } else {
            0
        };
        let fallback = match attrs.0.get("textAppearance") {
            None => None,
            Some(Value::Reference(0x01030042)) => Some(22.),
            Some(Value::Reference(0x01030044)) => Some(18.),
            Some(Value::Reference(0x01030046)) => Some(14.),
            _ => return Err(Bad),
        };
        let color = match attrs.0.get("textColor") {
            None => None,
            Some(Value::Reference(id)) => Some(*self.res.colors.get(id).ok_or(Bad)?),
            _ => return Err(Bad),
        };
        let spacing = match attrs.0.get("lineSpacingMultiplier") {
            None => 1.,
            Some(Value::Float(raw)) => f32::from_bits(*raw),
            Some(Value::Integer(n)) => *n as f32,
            _ => return Err(Bad),
        };
        if !(1.0..=3.0).contains(&spacing) {
            return Err(Bad);
        }
        let size = dimension(&attrs, "textSize", 2)?
            .map(|v| v.clamp(10., 42.))
            .or(fallback);
        let padding = dimension(&attrs, "padding", 1)?
            .unwrap_or(0.)
            .clamp(0., 40.) as u16;
        if (kind.container() && (text.is_some() || size.is_some() || (depth > 0 && padding > 0)))
            || (!matches!(kind, Node::Column | Node::Row) && attrs.0.contains_key("orientation"))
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
            hint,
            max_units,
            size,
            spacing,
            color,
            centered,
            enabled: attrs.yes("enabled"),
            checked: match attrs.0.get("checked") {
                None => false,
                Some(Value::Integer(value)) => *value != 0,
                _ => return Err(Bad),
            },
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
