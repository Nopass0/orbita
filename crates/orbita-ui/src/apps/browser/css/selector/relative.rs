//! Match :has() forward from its subject, without allocating a candidate list.
//! Branches, nested chains and backtracking all share one visit limit. Running
//! out rejects the full selector, including a negated :has().
use super::{MATCH_STEPS, MAX_TESTS, Relation, Selector, Tree, Viewport, split};
use alloc::vec::Vec;

const VISITS: usize = 256;
pub(super) struct Work {
    ancestors: usize,
    remaining: usize,
}

impl Work {
    pub fn new() -> Self {
        Self {
            ancestors: MATCH_STEPS,
            remaining: VISITS + 1,
        }
    }

    pub fn exhausted(&self) -> bool {
        self.remaining == 0
    }

    pub(super) fn ancestor(&mut self) -> bool {
        if self.ancestors == 0 {
            // A failed partial branch must not become true under :not().
            self.remaining = 0;
            return false;
        }
        self.ancestors -= 1;
        !self.exhausted()
    }

    pub(super) fn visit(&mut self) -> bool {
        self.remaining = self.remaining.saturating_sub(1);
        !self.exhausted()
    }
}

pub(super) fn parse(source: &str, depth: usize) -> Option<(Vec<Selector>, u32, u8)> {
    if source.trim_end().ends_with(',') {
        return None;
    }
    let (mut branches, mut weight, mut changes) = (Vec::new(), 0, 0);
    for raw in split(source, b',') {
        if branches.len() == MAX_TESTS {
            return None;
        }
        let (edge, rest) = match *raw.as_bytes().first()? {
            b'>' => (Relation::Child, &raw[1..]),
            b'+' => (Relation::Next, &raw[1..]),
            b'~' => (Relation::Later, &raw[1..]),
            _ => (Relation::Descendant, raw),
        };
        let mut branch = Selector::parse_at(rest, depth, false)?;
        if branch.generated != 0 || branch.host || branch.slotted.is_some() {
            return None;
        }
        branch.parts.first_mut()?.1 = edge;
        weight = weight.max(branch.specificity);
        for (compound, _) in &branch.parts {
            changes |= compound.dynamic;
        }
        branches.push(branch);
    }
    (!branches.is_empty()).then_some((branches, weight, changes))
}

pub(super) fn matches(
    branches: &[Selector],
    t: &Tree,
    i: usize,
    view: Viewport,
    work: &mut Work,
) -> bool {
    branches
        .iter()
        .any(|branch| search(branch, 0, t, i, view, work))
}

fn search(
    branch: &Selector,
    part: usize,
    t: &Tree,
    from: usize,
    view: Viewport,
    work: &mut Work,
) -> bool {
    let (compound, edge) = &branch.parts[part];
    let anchor = &t.nodes[from];
    let siblings = matches!(edge, Relation::Next | Relation::Later);
    let (mut i, end) = if siblings {
        if from == 0 {
            return false;
        }
        (anchor.end, t.nodes[anchor.parent].end)
    } else {
        (from + 1, anchor.end)
    };
    while i < end {
        if !work.visit() {
            return false;
        }
        let node = &t.nodes[i];
        if node.tag != "#text"
            && node.scope == anchor.scope
            && match edge {
                Relation::Descendant => true,
                Relation::Child => t.selector_parent(i) == from,
                Relation::Next | Relation::Later => t.selector_parent(i) == t.selector_parent(from),
            }
        {
            if compound.test(t, i, view, work)
                && (part + 1 == branch.parts.len() || search(branch, part + 1, t, i, view, work))
            {
                return true;
            }
            if matches!(edge, Relation::Next) {
                return false;
            }
        }
        // Only a host can have direct light children under a projection slot.
        i = if matches!(edge, Relation::Descendant)
            || (!siblings && anchor.host && node.scope != anchor.scope)
        {
            i + 1
        } else {
            node.end
        };
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    use serde_json::json;

    #[test]
    fn search_is_anchored_including_sibling_steps_and_selector_lists() {
        let tree = Tree::parse(
            r#"<aside><h1></h1>
            <section class="content"><ul><li><input type="checkbox"></li></ul>
            <label><select><option selected value="zip">zip</option></select></label></section>
            <footer></footer></aside><div class="elsewhere"></div>"#,
        )
        .unwrap();
        let check = |tag: &str, selector: &str| {
            let i = tree.nodes.iter().position(|n| n.tag == tag).unwrap();
            Selector::parse(selector)
                .unwrap()
                .matches(&tree, i, Viewport::default())
        };
        assert!(check("h1", "h1:has(+ .content)"));
        assert!(check("h1", ":has(+.content > ul > li input)"));
        assert!(check("h1", "h1:has(.absent, ~ footer)"));
        assert!(check("li", "li:has(>input[type=checkbox])"));
        assert!(check(
            "label",
            r#":has(select option[selected]:not([value=""]))"#
        ));
        assert!(check("section", ":is(:has(select), button)"));
        assert!(check("footer", ":not(:has(input))"));
        assert!(!check("li", ":has(.elsewhere)"));
        assert!(!check("ul", ":has(>input)"));
        assert!(!check("h1", ":has(+ footer)"));
        assert!(!check("h1", ":has(~ .elsewhere)"));
        assert!(!check("footer", ":has(~ h1)"));
    }

    #[test]
    fn relational_rules_do_not_alias_by_path_or_ignore_focus_changes() {
        let tree = Tree::parse(
            r#"<style>label:has(+ input:focus) { color: blue }</style>
            <label></label><input><label></label><label></label>"#,
        )
        .unwrap();
        let sheet = super::super::super::Sheet::load(&tree, &Default::default(), true);
        let input = tree.nodes.iter().position(|n| n.tag == "input");
        let idle = Viewport::default();
        let hover = Viewport {
            hover: input,
            ..idle
        };
        let focused = Viewport {
            focus: input,
            ..idle
        };
        assert!(!sheet.interaction_changed(&tree, idle, hover));
        assert!(sheet.interaction_changed(&tree, idle, focused));
        let selector = Selector::parse("label:has(+ input:focus)").unwrap();
        assert!(!selector.path_only());
        let first = input.unwrap() - 1;
        assert!(selector.matches(&tree, first, focused));
        assert!(!selector.matches(&tree, first, idle));
        let peer = Selector::parse("label:has(+ label)").unwrap();
        assert!(!peer.matches(&tree, first, idle));
        assert!(peer.matches(&tree, first + 2, idle));
        assert!(!peer.matches(&tree, first + 3, idle));
    }

    #[test]
    fn invalid_chains_reject_the_whole_selector_and_specificity_uses_the_maximum() {
        for invalid in [
            ":has()",
            ":has(>)",
            ":has(a,)",
            ":has(,b)",
            ":has(a +)",
            ":has(.valid,li::before)",
            ":has(:is(:has(a)))",
            ":has(:host)",
            ":has(:has(a))",
        ] {
            assert!(Selector::parse(invalid).is_none(), "{invalid}");
        }
        assert_eq!(
            Selector::parse("a:has(.link, #active)")
                .unwrap()
                .specificity,
            Selector::parse("a#active").unwrap().specificity
        );
        assert_eq!(
            Selector::parse("a:where(:has(#active))")
                .unwrap()
                .specificity,
            1
        );
    }

    #[test]
    fn exhausted_search_cannot_make_a_negated_selector_match() {
        let tree =
            Tree::parse(&format!("<main>{}<i></i></main>", "<b></b>".repeat(VISITS))).unwrap();
        let i = tree
            .nodes
            .iter()
            .position(|node| node.tag == "main")
            .unwrap();
        let check = |s: &str| {
            Selector::parse(s)
                .unwrap()
                .matches(&tree, i, Viewport::default())
        };
        assert!(check("main:has(> b)"));
        assert!(!check("main:not(:has(i))"));
        assert!(!check("main:has(i)"));
        assert!(!check("main:not(:has(span, b))"));
    }

    #[test]
    fn shadow_internals_stay_hidden_and_light_children_follow_their_host() {
        let tree = Tree::replace(&[
            json!([1, 0, "html", [], ""]),
            json!([2, 1, "head", [], ""]),
            json!([3, 1, "body", [], ""]),
            json!([4, 3, "x-panel", [], "", 1]),
            json!([5, 4, "div", [], ""]),
            json!([6, 5, "slot", [], ""]),
            json!([7, 6, "a", [], "", 2]),
            json!([8, 7, "span", [], ""]),
        ])
        .unwrap();
        let check = |s: &str| {
            Selector::parse(s)
                .unwrap()
                .matches(&tree, 3, Viewport::default())
        };
        assert!(check("x-panel:has(> a span)"));
        assert!(!check("x-panel:has(div)"));
        assert!(!check("x-panel:has(slot)"));
        assert!(!check("x-panel:has(> span)"));
    }
}
