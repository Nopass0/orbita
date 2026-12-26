//! Structural selectors count element siblings, ignoring text. Traversal by
//! type shares the relative selector work budget, including inside :has().
use super::{Tree, relative::Work};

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
}

impl Ordinal {
    pub fn one(order: Order) -> Self {
        Self { order, a: 0, b: 1 }
    }

    pub fn parse(order: Order, value: &str) -> Option<Self> {
        let value = value.trim().to_ascii_lowercase();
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
        Some(Self { order, a, b })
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

    fn typed(&self, tree: &Tree, i: usize, last: bool, work: &mut Work) -> bool {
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
            if node.scope == subject.scope && node.tag == subject.tag {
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

    pub fn matches(&self, tree: &Tree, i: usize, work: &mut Work) -> bool {
        let node = &tree.nodes[i];
        if i == 0 {
            return self.accepts(1);
        }
        match self.order {
            Order::Child => self.accepts(node.position),
            Order::LastChild => self.accepts(tree.nodes[node.parent].elements - node.position + 1),
            Order::Type => self.typed(tree, i, false, work),
            Order::LastType => self.typed(tree, i, true, work),
            Order::OnlyType => self.typed(tree, i, false, work) && self.typed(tree, i, true, work),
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
