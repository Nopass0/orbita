//! Structural selectors count element siblings, ignoring text. Traversal by
//! type and by selector list shares the relative work budget, even under
//! negation or inside :has().
use super::{MAX_TESTS, Selector, Tree, Viewport, relative::Work, split};
use alloc::vec::Vec;

pub(super) enum Order {
    Child,
    LastChild,
    Type,
    LastType,
    OnlyType,
}

pub(super) struct Ordinal {
    order: Order,
    a: i32,
    b: i32,
    filters: Vec<Selector>,
}

impl Ordinal {
    pub fn one(order: Order) -> Self {
        Self {
            order,
            a: 0,
            b: 1,
            filters: Vec::new(),
        }
    }

    pub fn parse(
        order: Order,
        value: &str,
        depth: usize,
        allow_has: bool,
    ) -> Option<(Self, u32, u8)> {
        let mut filters = Vec::new();
        let (mut weight, mut changes) = (0, 0);
        // Only the formula is ASCII case-insensitive. CSS class names and
        // quoted attribute values in the filter must retain their spelling.
        let formula = if let Some(at) = value.as_bytes().windows(4).position(|v| {
            v[0].is_ascii_whitespace()
                && v[1..3].eq_ignore_ascii_case(b"of")
                && v[3].is_ascii_whitespace()
        }) {
            if !matches!(order, Order::Child | Order::LastChild) {
                return None;
            }
            let list = value[at + 4..].trim();
            if list.is_empty() || list.ends_with(',') {
                return None;
            }
            for part in split(list, b',') {
                if filters.len() == MAX_TESTS {
                    return None;
                }
                let branch = Selector::parse_at(part, depth, allow_has)?;
                if branch.generated != 0 || branch.needs_shadow() {
                    return None;
                }
                weight = weight.max(branch.specificity);
                for (compound, _) in &branch.parts {
                    changes |= compound.dynamic;
                }
                filters.push(branch);
            }
            &value[..at]
        } else {
            value
        };
        let value = formula.trim().to_ascii_lowercase();
        let (a, b) = match value.as_str() {
            "odd" => (2, 1),
            "even" => (2, 0),
            v => match v.split_once('n') {
                Some((scale, shift)) => {
                    let a = match scale {
                        "" | "+" => 1,
                        "-" => -1,
                        _ => scale.parse().ok()?,
                    };
                    let b = match shift.trim_start() {
                        "" => 0,
                        offset => {
                            let digits = offset.strip_prefix(['+', '-'])?.trim_start();
                            if !digits.bytes().all(|c| c.is_ascii_digit()) {
                                return None;
                            }
                            let magnitude = digits.parse::<i64>().ok()?;
                            i32::try_from(if offset.starts_with('-') {
                                -magnitude
                            } else {
                                magnitude
                            })
                            .ok()?
                        }
                    };
                    (a, b)
                }
                None => (0, v.parse().ok()?),
            },
        };
        Some((
            Self {
                order,
                a,
                b,
                filters,
            },
            weight,
            changes,
        ))
    }

    fn accepts(&self, position: usize) -> bool {
        let delta = position as i64 - i64::from(self.b);
        let a = i64::from(self.a);
        if a == 0 {
            delta == 0
        } else {
            delta % a == 0 && delta / a >= 0
        }
    }

    fn included(&self, tree: &Tree, i: usize, view: Viewport, work: &mut Work) -> bool {
        self.filters.iter().any(|branch| {
            if branch.parts.len() == 1 {
                branch.parts[0].0.test(tree, i, view, work)
            } else {
                branch.ancestor(
                    tree,
                    i,
                    branch.parts.len() - 1,
                    view,
                    tree.nodes[i].scope,
                    work,
                )
            }
        }) && !work.exhausted()
    }

    fn scan(&self, tree: &Tree, i: usize, last: bool, view: Viewport, work: &mut Work) -> bool {
        let subject = &tree.nodes[i];
        let end = tree.nodes[subject.parent].end;
        let mut position = 1;
        let mut cursor = if last {
            Some(subject.end)
        } else {
            subject.previous
        };
        while let Some(j) = cursor.filter(|&j| j < end) {
            if !work.visit() {
                return false;
            }
            let node = &tree.nodes[j];
            if node.scope == subject.scope
                && node.tag != "#text"
                && if self.filters.is_empty() {
                    node.tag == subject.tag
                } else {
                    self.included(tree, j, view, work)
                }
            {
                position += 1;
                // first-of-type and last-of-type are settled at the next
                // sibling with the same tag. Negative sequences also end.
                if self.a <= 0 && position as i64 > i64::from(self.b) {
                    return false;
                }
            }
            cursor = if last { Some(node.end) } else { node.previous };
        }
        self.accepts(position)
    }

    pub fn matches(&self, tree: &Tree, i: usize, view: Viewport, work: &mut Work) -> bool {
        let node = &tree.nodes[i];
        if !self.filters.is_empty() && !self.included(tree, i, view, work) {
            return false;
        }
        if i == 0 {
            return self.accepts(1);
        }
        if !self.filters.is_empty() {
            return self.scan(tree, i, matches!(self.order, Order::LastChild), view, work);
        }
        match self.order {
            Order::Child => self.accepts(node.position),
            Order::LastChild => self.accepts(tree.nodes[node.parent].elements - node.position + 1),
            Order::Type => self.scan(tree, i, false, view, work),
            Order::LastType => self.scan(tree, i, true, view, work),
            Order::OnlyType => {
                self.scan(tree, i, false, view, work) && self.scan(tree, i, true, view, work)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Selector, Tree, Viewport};
    use alloc::{format, vec::Vec};

    #[test]
    fn typed_indices_skip_text_and_other_tags_in_both_directions() {
        let t = Tree::parse(
            "<nav><h1>Title</h1><button>One</button> text \
            <p>note</p><button>Two</button><button>Three</button><footer></footer></nav>",
        )
        .unwrap();
        let indices = t
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| (n.tag == "button").then_some(i))
            .collect::<Vec<_>>();
        let check = |query: &str| {
            let selector = Selector::parse(query).unwrap();
            assert!(!selector.path_only());
            indices
                .iter()
                .map(|&i| selector.matches(&t, i, Viewport::default()))
                .collect::<Vec<_>>()
        };
        assert_eq!(check(":first-of-type"), [true, false, false]);
        assert_eq!(check(":last-of-type"), [false, false, true]);
        assert_eq!(check(":only-of-type"), [false, false, false]);
        assert_eq!(check(":nth-of-type(ODD)"), [true, false, true]);
        assert_eq!(check(":nth-last-of-type(-N + 2)"), [false, true, true]);
        assert_eq!(check(":nth-last-child(2n + 1)"), [true, true, false]);
        assert_eq!(check(":not(:nth-of-type(2))"), [true, false, true]);
        let h = t.nodes.iter().position(|node| node.tag == "h1").unwrap();
        assert!(
            Selector::parse("h1:only-of-type:has(~ button:nth-of-type(3))")
                .unwrap()
                .matches(&t, h, Viewport::default())
        );
    }

    #[test]
    fn filtered_positions_preserve_case_specificity_and_count_matching_elements_only() {
        let tree = Tree::parse(
            r#"<main><p class=Card></p>text<p hidden class=Card></p>
            <article id=pin></article><p class=card></p><p class=Card></p></main>"#,
        )
        .unwrap();
        let main = tree.nodes.iter().position(|n| n.tag == "main").unwrap();
        let check = |raw: &str| {
            let selector = Selector::parse(raw).unwrap();
            assert!(!selector.path_only());
            tree.children(main)
                .filter(|&i| tree.nodes[i].tag != "#text")
                .map(|i| selector.matches(&tree, i, Viewport::default()))
                .collect::<Vec<_>>()
        };
        let query = ":nth-child(2n + 1 OF main > .Card:not([hidden]), #pin)";
        assert_eq!(check(query), [true, false, false, false, true]);
        assert_eq!(
            Selector::parse(query).unwrap().specificity,
            (1 << 20) + (1 << 10)
        );
        assert_eq!(
            check(":nth-last-child(2 of main > .Card:not([hidden]), #pin)"),
            [false, false, true, false, false]
        );
        assert_eq!(
            check(":nth-child(2\tof\n.Card)"),
            [false, true, false, false, false]
        );
        assert_eq!(
            check(":nth-last-child(1 of article + .card)"),
            [false, false, false, true, false]
        );
        for invalid in [
            ":nth-child(2 of)",
            ":nth-child(1 of ,p)",
            ":nth-child(1 of p,)",
            ":nth-child(2 of ::before)",
            ":nth-child(n of :host)",
            ":nth-child(2 of +p)",
            ":has(:nth-child(2 of :has(span)))",
        ] {
            assert!(Selector::parse(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn focus_in_a_filter_invalidates_later_siblings_and_scans_are_bounded() {
        let tree = Tree::parse(
            r#"<style>button:nth-child(2 of input:focus, button){color:red}</style>
            <main><input><button>Save</button></main>"#,
        )
        .unwrap();
        let input = tree.nodes.iter().position(|n| n.tag == "input");
        let button = tree.nodes.iter().position(|n| n.tag == "button").unwrap();
        let idle = Viewport::default();
        let focus = Viewport {
            focus: input,
            ..idle
        };
        let selector = Selector::parse("button:nth-child(2 of input:focus, button)").unwrap();
        assert!(!selector.matches(&tree, button, idle));
        assert!(selector.matches(&tree, button, focus));
        let sheet = super::super::super::Sheet::load(&tree, &Default::default(), true);
        assert!(sheet.interaction_changed(&tree, idle, focus));
        let tree = Tree::parse(&format!("<main>{}<b></b></main>", "<i></i>".repeat(260))).unwrap();
        let b = tree.nodes.iter().position(|n| n.tag == "b").unwrap();
        for raw in [
            ":not(:nth-child(3n of :is(i,b)))",
            ":not(:nth-child(3n of main > *))",
        ] {
            assert!(
                !Selector::parse(raw).unwrap().matches(&tree, b, idle),
                "{raw}"
            );
        }
    }

    #[test]
    fn unsupported_filters_and_malformed_indices_reject_the_selector() {
        for value in [
            "",
            "n2",
            "2n+-1",
            "2.5",
            "2n+",
            "1 of .row",
            "n + 2147483648",
        ] {
            assert!(
                Selector::parse(&format!(":nth-of-type({value})")).is_none(),
                "{value}"
            );
        }
        let tree = Tree::parse("<p>hello</p>").unwrap();
        assert!(
            Selector::parse(":root:only-child:first-of-type:nth-last-child(1)")
                .unwrap()
                .matches(&tree, 0, Viewport::default())
        );
    }

    #[test]
    fn long_sibling_scans_reject_negated_incomplete_results() {
        let tree = Tree::parse(&format!(
            "<main><b></b>{}<b></b></main>",
            "<i></i>".repeat(256)
        ))
        .unwrap();
        let first = tree.nodes.iter().position(|node| node.tag == "b").unwrap();
        let last = tree.nodes.iter().rposition(|node| node.tag == "b").unwrap();
        assert!(!Selector::parse(":not(:last-of-type)").unwrap().matches(
            &tree,
            first,
            Viewport::default()
        ));
        assert!(!Selector::parse(":not(:first-of-type)").unwrap().matches(
            &tree,
            last,
            Viewport::default()
        ));
    }
}
