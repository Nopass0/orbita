//! Inflation schema for text, controls and equal-weight LinearLayout rows. Layout XML
//! can reference a checked local Activity method for a gesture. It cannot
//! construct code, use reflection or access any shell actions.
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
    if let Some(i) = tree
        .items
        .iter()
        .position(|item| matches!(item.kind, Node::List | Node::Grid))
        && (i + 1 != tree.items.len()
            || (i > 0 && (tree.items[i].parent != Some(0) || tree.items[0].kind != Node::Column)))
    {
        return Err(Bad);
    }
    if tree.items.iter().any(|item| item.kind == Node::Web)
        && tree
            .items
            .iter()
            .filter(|item| !item.kind.container())
            .count()
            != 1
    {
        return Err(Bad);
    }
    if tree.items.is_empty()
        || tree.items.iter().enumerate().any(|(index, item)| {
            item.kind.container()
                && !matches!(item.kind, Node::List | Node::Grid | Node::Frame)
                && !tree.items.iter().any(|child| child.parent == Some(index))
        })
    {
        return Err(Bad);
    }
    // A checkedButton reference must name a direct RadioButton in
    // this group. IDs from another subtree cannot change its selection.
    for group in 0..tree.items.len() {
        if tree.items[group].kind != Node::RadioGroup {
            continue;
        }
        let id = tree.items[group].radio_id;
        let mut found = false;
        for item in tree.items.iter_mut().filter(|i| i.parent == Some(group)) {
            if item.id < 0 || item.kind != Node::Radio {
                return Err(Bad);
            }
            item.checked |= id == item.id;
            if item.checked && (found || id >= 0 && item.id != id) {
                return Err(Bad);
            }
            found |= item.checked;
        }
        if id >= 0 && !found {
            return Err(Bad);
        }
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
    const LAYOUT_STYLE: bool = true;

    fn enter(&mut self, _: &str, tag: &str, mut attrs: Attrs<'_>, depth: usize) -> Result<()> {
        if self.items.len() >= MAX_NODES || depth > 8 {
            return Err(Error::Limit);
        }
        // Resolve only dimension-bearing attributes. Later validation still
        // enforces each control's allowed attributes, units and bounds.
        for (&name, value) in &mut attrs.0 {
            if matches!(
                name,
                "padding"
                    | "paddingLeft"
                    | "paddingRight"
                    | "paddingTop"
                    | "paddingBottom"
                    | "layout_width"
                    | "layout_height"
                    | "layout_marginRight"
                    | "textSize"
                    | "columnWidth"
                    | "verticalSpacing"
                    | "horizontalSpacing"
            ) && let Value::Reference(id) = *value
            {
                *value = Value::Dimension(self.res.dimension(id)?.raw());
            }
        }
        let framed = self
            .items
            .first()
            .is_some_and(|item| item.kind == Node::Frame);
        let kind = match tag {
            "View" | "android.view.View" | "Space" | "android.widget.Space" => Node::Spacer,
            "FrameLayout" | "android.widget.FrameLayout" if depth == 0 => Node::Frame,
            "WebView" | "android.webkit.WebView" => Node::Web,
            "ImageView" | "android.widget.ImageView" => Node::Image,
            "GridView" | "android.widget.GridView" => Node::Grid,
            "RadioButton" | "android.widget.RadioButton" => Node::Radio,
            "RadioGroup" | "android.widget.RadioGroup"
                if attrs.number("orientation").unwrap_or(1) == 1 =>
            {
                Node::RadioGroup
            }
            "ToggleButton" | "android.widget.ToggleButton" => Node::ToggleButton,
            "SeekBar" | "android.widget.SeekBar" => Node::Seek,
            "ProgressBar" | "android.widget.ProgressBar" => Node::Progress,
            "Spinner" | "android.widget.Spinner" => Node::Spinner,
            "AutoCompleteTextView" | "android.widget.AutoCompleteTextView" => Node::Auto,
            "ListView" | "android.widget.ListView" => Node::List,
            "ScrollView" | "android.widget.ScrollView" if depth == 0 || framed && depth == 1 => {
                Node::Scroll
            }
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
        let weight = if kind == Node::Spacer {
            if framed
                || parent != Some(0)
                || self.items[0].kind != Node::Column
                || !self.items[0].fills_height
            {
                return Err(Bad);
            }
            spacer(&attrs)?
        } else {
            0.
        };
        let row = match parent.map(|index| self.items[index].kind) {
            None => false,
            Some(Node::Frame)
                if matches!(
                    kind,
                    Node::Column | Node::Scroll | Node::Button | Node::Text
                ) =>
            {
                false
            }
            Some(Node::Scroll)
                if kind == Node::Column && !self.items.iter().any(|item| item.parent == parent) =>
            {
                false
            }
            Some(Node::Column) if framed && matches!(kind, Node::Text | Node::Button) => false,
            Some(Node::Column) if !framed && kind != Node::Scroll => false,
            Some(Node::Row) if kind == Node::Web => false,
            Some(Node::RadioGroup) if kind == Node::Radio => false,
            Some(Node::Row) if !kind.container() && !kind.editable() && kind != Node::Spinner => {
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
                    | "paddingLeft"
                    | "paddingRight"
                    | "paddingTop"
                    | "paddingBottom"
                    | "enabled"
                    | "gravity"
                    | "orientation"
                    | "text"
                    | "textSize"
            ) && !(kind == Node::Text
                && matches!(
                    *name,
                    "textAppearance" | "textColor" | "textStyle" | "lineSpacingMultiplier" | "ems"
                ))
                && !(*name == "onClick"
                    && (matches!(kind, Node::Button | Node::Text) || kind.checkable()))
                && !(framed && *name == "visibility")
                && !(row && *name == "layout_marginRight")
                && !(kind.meter() && matches!(*name, "max" | "progress" | "indeterminate"))
                && !(kind == Node::Progress && *name == "style")
                && !(kind == Node::Image && *name == "contentDescription")
                && !(kind == Node::RadioGroup && *name == "checkedButton")
                && !(kind == Node::ToggleButton && matches!(*name, "textOn" | "textOff"))
                && !(kind.checkable() && *name == "checked")
                && !(kind == Node::Auto && *name == "completionThreshold")
                && !(matches!(kind, Node::List | Node::Grid)
                    && matches!(*name, "choiceMode" | "drawSelectorOnTop"))
                && !(kind == Node::Grid
                    && matches!(
                        *name,
                        "horizontalSpacing"
                            | "verticalSpacing"
                            | "stretchMode"
                            | "columnWidth"
                            | "numColumns"
                    ))
                && !(kind.editable()
                    && matches!(*name, "hint" | "singleLine" | "maxLength" | "inputType"))
        }) {
            return Err(Bad);
        }
        let click = match attrs.0.get("onClick") {
            None => None,
            Some(Value::String(name)) if crate::dex::callback_name(name) => {
                Some(String::from(*name))
            }
            _ => return Err(Bad),
        };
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
        // A short labelled value (e.g. 2 ems before a SeekBar) consumes
        // only its requested width. Remaining cells get equal weights.
        let ems = match attrs.0.get("ems") {
            None => 0,
            Some(Value::Integer(n @ 1..=10)) if row && kind == Node::Text => *n as u8,
            _ => return Err(Bad),
        };
        if row && ems == 0 {
            let weight = match attrs.0.get("layout_weight") {
                Some(Value::Float(v)) => f32::from_bits(*v),
                Some(Value::Integer(v)) => *v as f32,
                _ => return Err(Bad),
            };
            if weight != 1. || dimension(&attrs, "layout_width", 1)? != Some(0.) {
                return Err(Bad);
            }
        } else if kind != Node::Spacer
            && (attrs.0.contains_key("layout_weight")
                || !matches!(
                    attrs.number("layout_width"),
                    Some(0xffff_ffff | 0xffff_fffe)
                ))
        {
            return Err(Bad);
        }
        let image_height = if kind == Node::Spacer
            || matches!(
                attrs.number("layout_height"),
                Some(0xffff_ffff | 0xffff_fffe)
            ) {
            192
        } else if kind == Node::Image {
            dimension(&attrs, "layout_height", 1)?
                .ok_or(Bad)?
                .clamp(32., 384.) as u16
        } else {
            return Err(Bad);
        };
        let mut label = |name| match attrs.0.get(name) {
            Some(Value::Reference(n)) => self.res.reference(*n).map(Some),
            Some(Value::String(s)) => self.res.literal(s).map(Some),
            None => Ok(None),
            _ => Err(Bad),
        };
        let text = if kind == Node::Image {
            if attrs.0.contains_key("text") {
                return Err(Bad);
            }
            label("contentDescription")?
        } else {
            label("text")?
        };
        let hint = label("hint")?;
        let off = label("textOff")?;
        let on = label("textOn")?;
        if kind == Node::ToggleButton && text.is_some() {
            return Err(Bad);
        }
        let toggle = if kind == Node::ToggleButton {
            Some([
                match off {
                    Some(v) => v,
                    None => self.res.literal("OFF")?,
                },
                match on {
                    Some(v) => v,
                    None => self.res.literal("ON")?,
                },
            ])
        } else {
            None
        };
        let radio_id = match attrs.0.get("checkedButton") {
            Some(Value::Reference(id)) if self.ids.contains(id) => *id as i32,
            None => -1,
            _ => return Err(Bad),
        };
        // A one-line, non-secret field. Passwords and unsupported input
        // modes must never fall back to a visible plain text widget.
        let max_units = if kind.editable() {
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
            Some(Value::Color(argb)) => Some(*argb),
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
        let units = match attrs.0.get("textSize") {
            Some(Value::Dimension(raw)) if raw & 0xcf == 1 => 1,
            _ => 2,
        };
        let bold = match attrs.0.get("textStyle") {
            None => None,
            Some(Value::Integer(0)) => Some(false),
            Some(Value::Integer(1)) => Some(true),
            _ => return Err(Bad),
        };
        let size = dimension(&attrs, "textSize", units)?
            .map(|v| kind.label_size(v))
            .or(fallback);
        let padding = insets(&attrs)?;
        let frame = if framed || kind == Node::Frame {
            Some(frame_params(&attrs, kind, padding, &self.items, parent)?)
        } else {
            None
        };
        if (kind.container()
            && (text.is_some() || size.is_some() || (depth > 0 && !framed && padding != [0; 4])))
            || (!matches!(
                kind,
                Node::Frame | Node::Column | Node::Row | Node::RadioGroup
            ) && attrs.0.contains_key("orientation"))
        {
            return Err(Bad);
        }
        let gravity = attrs.number("gravity").map(|g| g & 7);
        let inherited = parent.map(|slot| &self.items[slot]).filter(|item| {
            !framed
                && item.kind == Node::Column
                && kind == Node::Text
                && gravity.is_none()
                && attrs.number("layout_width") == Some(0xffff_fffe)
        });
        let centered = gravity.map_or(kind == Node::Button, |g| g == 1)
            || inherited.is_some_and(|item| item.centered);
        let right_aligned = gravity == Some(5) || inherited.is_some_and(|item| item.right_aligned);
        self.stack.push(self.items.len());
        self.items.push(Item {
            frame,
            kind,
            parent,
            id,
            click,
            text,
            hint,
            max_units,
            picker: picker(&attrs, kind)?,
            size,
            bold,
            weight,
            fills_height: attrs.number("layout_height") == Some(u32::MAX),
            image_height,
            spacing,
            color,
            centered,
            right_aligned,
            enabled: attrs.yes("enabled"),
            checked: match attrs.0.get("checked") {
                None => false,
                Some(Value::Integer(value)) => *value != 0,
                _ => return Err(Bad),
            },
            meter: meter(&attrs, kind)?,
            ems,
            radio_id,
            toggle,
            padding,
        });
        Ok(())
    }
    fn leave(&mut self, _: &str, _: usize) {
        self.stack.pop();
    }
}

// Android TypedValue complex dimensions, positive dp/sp. Pixel density
// is modeled by the shell's own logical scale.
// The profile supports overlapping, untransformed text/button layers
// and vertical columns with at most one independently scrolling viewport.
// Never flatten an unsupported child into a different kind of layout.
fn frame_params(
    attrs: &Attrs<'_>,
    kind: Node,
    padding: [u16; 4],
    items: &[Item],
    parent: Option<usize>,
) -> Result<FrameParams> {
    let full_width = matches!(attrs.0.get("layout_width"), Some(Value::Integer(u32::MAX)));
    let wrap_width = matches!(
        attrs.0.get("layout_width"),
        Some(Value::Integer(0xffff_fffe))
    );
    let full_height = matches!(attrs.0.get("layout_height"), Some(Value::Integer(u32::MAX)));
    let wrap_height = matches!(
        attrs.0.get("layout_height"),
        Some(Value::Integer(0xffff_fffe))
    );
    if !(full_width || wrap_width)
        || !(full_height || wrap_height)
        || kind.container() && (!full_width || !attrs.yes("enabled"))
    {
        return Err(Bad);
    }
    let center = if kind.container() {
        match attrs.0.get("gravity") {
            None => false,
            Some(Value::Integer(0x11)) if kind == Node::Column && full_height => true,
            _ => return Err(Bad),
        }
    } else {
        false
    };
    let owner = parent.map(|i| items[i].kind);
    match (kind, owner) {
        (Node::Frame, None)
            if full_height
                && padding == [0; 4]
                && matches!(attrs.0.get("orientation"), None | Some(Value::Integer(1))) => {}
        (Node::Scroll, Some(Node::Frame))
            if full_height
                && padding == [0; 4]
                && !items.iter().any(|item| item.kind == Node::Scroll) => {}
        (Node::Column, Some(Node::Frame)) if full_height => {}
        (Node::Column, Some(Node::Scroll)) if wrap_height => {}
        (Node::Text | Node::Button, Some(Node::Frame | Node::Column)) if wrap_height => {}
        _ => return Err(Bad),
    }
    // Android XML encodes the visibility enum as 0/1/2. The View API
    // accepts the corresponding bit flags 0/4/8.
    let visibility = match attrs.0.get("visibility") {
        None | Some(Value::Integer(0)) => Visibility::Visible,
        Some(Value::Integer(1)) => Visibility::Invisible,
        Some(Value::Integer(2)) => Visibility::Gone,
        _ => return Err(Bad),
    };
    Ok(FrameParams {
        visibility,
        center,
        wrap_width,
    })
}

fn dimension(attrs: &Attrs<'_>, name: &str, unit: u32) -> Result<Option<f32>> {
    match attrs.0.get(name) {
        Some(Value::Dimension(raw)) if raw & 0xcf == unit => {
            let n = Dimension::new(*raw)?.logical();
            if n < 0. {
                return Err(Bad);
            }
            Ok(Some(n))
        }
        None => Ok(None),
        _ => Err(Bad),
    }
}

// A plain, unlabelled View is permitted only as a passive spacer. It
// cannot obscure or capture taps, bind an ID, or install a listener.
fn spacer(attrs: &Attrs<'_>) -> Result<f32> {
    if attrs
        .0
        .keys()
        .any(|name| !matches!(*name, "layout_width" | "layout_height" | "layout_weight"))
        || dimension(attrs, "layout_height", 1)? != Some(0.)
    {
        return Err(Bad);
    }
    if !matches!(
        attrs.number("layout_width"),
        Some(0xffff_ffff | 0xffff_fffe)
    ) {
        let width = dimension(attrs, "layout_width", 1)?.ok_or(Bad)?;
        if !(0.0..=1024.0).contains(&width) {
            return Err(Bad);
        }
    }
    let n = match attrs.0.get("layout_weight") {
        Some(Value::Float(bits)) => f32::from_bits(*bits),
        Some(Value::Integer(n)) => *n as f32,
        _ => return Err(Bad),
    };
    if !(1. / 65536. ..=1024.).contains(&n) {
        return Err(Bad);
    }
    Ok(n)
}

fn insets(attrs: &Attrs<'_>) -> Result<[u16; 4]> {
    let uniform = dimension(attrs, "padding", 1)?;
    let mut result = [uniform.unwrap_or(0.).clamp(0., 40.) as u16; 4];
    for (slot, name) in
        result
            .iter_mut()
            .zip(["paddingLeft", "paddingTop", "paddingRight", "paddingBottom"])
    {
        if let Some(dp) = dimension(attrs, name, 1)? {
            if uniform.is_some() || dp > 128. {
                return Err(Bad);
            }
            *slot = dp as u16;
        }
    }
    result[2] += dimension(attrs, "layout_marginRight", 1)?
        .unwrap_or(0.)
        .clamp(0., 40.) as u16;
    Ok(result)
}

// Match only the control's supported XML contract. In particular, a
// multiple-choice list needs a multiple-choice Android item layout as well.
fn meter(attrs: &Attrs<'_>, kind: Node) -> Result<super::Meter> {
    if let Some(style) = attrs.0.get("style")
        && !matches!(
            style,
            Value::Attribute(0x0101_0078)
                | Value::Reference(
                    0x0103_001f
                        | 0x0103_009a
                        | 0x0103_00c5
                        | 0x0103_0151
                        | 0x0103_0185
                        | 0x0103_0277
                        | 0x0103_02b8
                )
        )
    {
        return Err(Bad);
    }
    let mut range = super::Meter::default();
    if kind.meter() {
        if !matches!(attrs.0.get("indeterminate"), None | Some(Value::Integer(0)))
            || attrs.0.contains_key("text")
            || attrs.0.contains_key("textSize")
        {
            return Err(Bad);
        }
        let number = |key, fallback| match attrs.0.get(key) {
            None => Ok(fallback),
            Some(Value::Integer(v)) => u16::try_from(*v).map_err(|_| Bad),
            _ => Err(Bad),
        };
        range.maximum = number("max", 100)?;
        range.value = number("progress", 0)?.min(range.maximum);
    }
    Ok(range)
}

fn picker(attrs: &Attrs<'_>, kind: Node) -> Result<Picker> {
    let mut spec = Picker::default();
    if matches!(kind, Node::List | Node::Grid) {
        if !matches!(
            attrs.0.get("drawSelectorOnTop"),
            None | Some(Value::Integer(0))
        ) {
            return Err(Bad);
        }
        spec.choice = match attrs.0.get("choiceMode") {
            None | Some(Value::Integer(0)) => Choice::Plain,
            Some(Value::Integer(1)) if kind == Node::List => Choice::Single,
            Some(Value::Integer(2)) if kind == Node::List => Choice::Multiple,
            _ => return Err(Bad),
        };
    }
    if kind == Node::Grid {
        let gap = |name| -> Result<u8> {
            let n = dimension(attrs, name, 1)?.unwrap_or(0.);
            if n > 72. {
                return Err(Bad);
            }
            Ok(n as u8)
        };
        spec.columns = match attrs.0.get("numColumns") {
            Some(Value::Integer(0xffff_ffff)) => 0,
            Some(Value::Integer(n @ 1..=6)) => *n as u8,
            None => 1,
            _ => return Err(Bad),
        };
        let width = dimension(attrs, "columnWidth", 1)?.unwrap_or(72.);
        if !(40.0..=480.0).contains(&width)
            || !matches!(attrs.0.get("stretchMode"), None | Some(Value::Integer(2)))
        {
            return Err(Bad);
        }
        spec.width = width as u16;
        spec.row_gap = gap("verticalSpacing")?;
        spec.gap = gap("horizontalSpacing")?;
    }
    if kind == Node::Auto {
        spec.threshold = match attrs.0.get("completionThreshold") {
            None => 2,
            Some(Value::Integer(n)) if *n <= u32::from(crate::activity::MAX_UNITS) => {
                (*n as u16).max(1)
            }
            _ => return Err(Bad),
        };
    }
    Ok(spec)
}

#[cfg(test)]
mod dimension_tests {
    use super::*;

    #[test]
    fn dimension_references_keep_control_units_and_side_order() {
        let item = |unit: u32, name, value| {
            let mut res = Resources::default();
            for (id, dp) in [(0x7f03_0000, 16u32), (0x7f03_0001, 16), (0x7f03_0002, 72)] {
                res.dimensions
                    .insert(id, Dimension::new((dp << 8) | unit).unwrap());
            }
            let ids = BTreeSet::new();
            let mut tree = Tree {
                res: &mut res,
                ids: &ids,
                items: Vec::new(),
                stack: Vec::new(),
            };
            let mut attrs = Attrs(BTreeMap::from([
                ("layout_width", Value::Integer(u32::MAX)),
                ("layout_height", Value::Integer(u32::MAX)),
                ("paddingLeft", Value::Reference(0x7f03_0000)),
                ("paddingTop", Value::Reference(0x7f03_0002)),
                ("paddingRight", Value::Reference(0x7f03_0000)),
                ("paddingBottom", Value::Reference(0x7f03_0001)),
            ]));
            attrs.0.insert(name, value);
            tree.enter("", "TextView", attrs, 0)?;
            Ok::<_, Error>(tree.items[0].padding)
        };
        assert_eq!(
            item(1, "textSize", Value::Dimension(0x1202)),
            Ok([16, 72, 16, 16])
        );
        assert!(item(2, "textSize", Value::Dimension(0x1202)).is_err());
        assert!(item(1, "padding", Value::Dimension(1)).is_err());
        assert!(item(1, "paddingTop", Value::Reference(0x0101_0000)).is_err());
        assert!(item(1, "paddingTop", Value::Dimension(0xffff_ff01)).is_err());
        assert!(item(1, "text", Value::Reference(0x7f03_0000)).is_err());
    }
}

#[cfg(test)]
mod weighted_tests {
    use super::*;

    #[test]
    fn only_plain_finite_weighted_views_may_fill_an_unused_column() {
        let mut attrs = Attrs(BTreeMap::from([
            ("layout_width", Value::Dimension(0x0101)),
            ("layout_height", Value::Dimension(1)),
            ("layout_weight", Value::Float(1f32.to_bits())),
        ]));
        assert_eq!(spacer(&attrs), Ok(1.));
        for value in [0., -1., f32::NAN, f32::INFINITY, 2048.] {
            attrs
                .0
                .insert("layout_weight", Value::Float(value.to_bits()));
            assert!(spacer(&attrs).is_err());
        }
        attrs.0.insert("layout_weight", Value::Integer(2));
        assert_eq!(spacer(&attrs), Ok(2.));
        for key in ["text", "onClick", "id", "visibility", "clickable"] {
            attrs.0.insert(key, Value::String("injected"));
            assert!(spacer(&attrs).is_err());
            attrs.0.remove(key);
        }
        attrs.0.insert("layout_height", Value::Dimension(0x1001));
        assert!(spacer(&attrs).is_err());
    }

    #[test]
    fn horizontal_progress_requires_a_known_framework_style() {
        let mut attrs = Attrs(BTreeMap::from([
            ("max", Value::Integer(1000)),
            ("style", Value::Reference(0x0103_0277)),
        ]));
        assert_eq!(meter(&attrs, Node::Progress).unwrap().maximum, 1000);
        attrs.0.insert("style", Value::Attribute(0x0101_0078));
        assert_eq!(meter(&attrs, Node::Progress).unwrap().maximum, 1000);
        for bad in [
            Value::Attribute(0x0103_0277),
            Value::Reference(0x0101_0078),
            Value::Reference(0x7f03_0277),
            Value::Integer(0x0103_0277),
            Value::Reference(0x0103_0238),
        ] {
            attrs.0.insert("style", bad);
            assert!(meter(&attrs, Node::Progress).is_err());
        }
    }

    #[test]
    fn signed_gauge_keeps_geometry_theme_and_button_while_meter_changes() {
        let bytes = include_bytes!("../../tests/gauge/Gauge.apk");
        let package = crate::Package::inspect(bytes.to_vec()).unwrap();
        package.installable().unwrap();
        let shortcut = crate::Shortcut::inspect(bytes, "dev.orbita.gauge", "en").unwrap();
        assert!(package.icon().is_none() && shortcut.png.is_none());
        assert!(package.vector_icon().is_some());
        assert_eq!(package.vector_icon(), shortcut.vector_icon.as_deref());
        let mut app = package.launch().unwrap();
        assert_eq!(app.window_theme(), Some(WindowTheme::Light));
        assert_eq!(app.insets(), [18; 4]);
        assert_eq!(app.views().len(), 7);
        for (i, weight) in [(0, 1.), (4, 2.)] {
            let gap = &app.views()[i];
            assert_eq!(gap.kind, crate::Widget::Spacer);
            assert_eq!(gap.weight, weight);
            assert!(!gap.interactive && !gap.long_press && gap.text.is_empty());
        }
        assert_eq!(app.views()[1].bold, Some(true));
        assert_eq!(app.views()[1].text_sp, Some(72.));
        assert_eq!(app.views()[2].bold, Some(false));
        assert!(app.views()[1].centered && app.views()[2].centered && app.views()[6].centered);
        assert_eq!(app.views()[3].progress(), Some((420, 1000)));
        assert!(app.views()[5].interactive);
        app.click(5).unwrap();
        assert_eq!(app.views()[1].text, "100%");
        assert_eq!(app.views()[3].progress(), Some((1000, 1000)));
        assert_eq!(app.views()[0].weight, 1.);
    }

    #[cfg(any(unix, windows))]
    #[test]
    #[ignore = "requires the original app.lightmeter 1.0 APK"]
    fn public_light_meter_is_read_as_data_only() {
        extern crate std;
        let bytes = std::fs::read(std::env::var_os("ORBITA_LIGHT_METER_APK").unwrap()).unwrap();
        let archive = crate::Archive::open(&bytes).unwrap();
        let (info, _) = crate::Info::read(&archive).unwrap();
        assert_eq!(info.id, "app.lightmeter");
        let (mut res, icon) = Resources::read_with_icon(&archive, &info.id, info.icon).unwrap();
        res.bind_themes(&info.activity_themes);
        assert_eq!(res.initial_theme(Some(0)), Some(WindowTheme::Light));
        let Some(IconFile::Vector(data)) = icon else {
            panic!("missing vector")
        };
        let svg = core::str::from_utf8(&data).unwrap();
        assert_eq!(svg.matches("<path ").count(), 2);
        assert!(svg.contains("#1f2937") && svg.contains("#fbbf24"));
        assert!(svg.contains("a22,22"));
        let items = res.layouts.values().next().unwrap();
        assert_eq!(items.len(), 12);
        assert_eq!(items[0].padding, [24; 4]);
        for index in [1, 8] {
            assert_eq!(items[index].kind, Node::Spacer);
            assert_eq!(items[index].weight, 1.);
        }
        assert_eq!(items[2].size, Some(72.));
        assert_eq!(items[2].bold, Some(true));
        assert!(items[2].centered && items[3].centered && items[11].centered);
        assert_eq!(items[5].kind, Node::Progress);
        assert_eq!(items[5].meter.maximum, 1000);
        assert_eq!(items[5].padding, [0, 16, 0, 0]);
        assert_eq!(res.text(items[9].text.unwrap()).unwrap(), "Hold reading");
        assert_eq!(
            res.text(items[10].text.unwrap()).unwrap(),
            "Reset min / max"
        );
    }
}
