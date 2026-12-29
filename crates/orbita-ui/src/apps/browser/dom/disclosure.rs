//! A hidden disclosure subtree is still part of the DOM. The first direct
//! summary controls its parent, even when a nested span receives the click.
use super::{ATTRS, MAX_DOCUMENT, TOTAL_ATTRS, Tree};

impl Tree {
    pub fn summary(&self, owner: usize) -> Option<usize> {
        self.children(owner)
            .find(|&i| self.nodes[i].tag == "summary")
    }

    pub fn toggle_details(&mut self, target: usize) -> Option<(u32, bool)> {
        let element = self.nodes.get(target)?;
        let owner = if element.tag == "summary" {
            element.parent
        } else {
            target
        };
        if self.nodes[owner].tag != "details" || self.summary(owner).unwrap_or(owner) != target {
            return None;
        }
        let open = !self.nodes[owner].has("open");
        if open {
            // The native default action must respect the same budgets as
            // a DOM update coming back from JavaScript.
            let mut count = 0;
            let mut bytes = "open".len() + self.provider_bytes();
            for node in &self.nodes {
                count += node.attrs.len();
                bytes += node.text.len();
                for (name, value) in &node.attrs {
                    bytes += name.len() + value.len();
                }
            }
            if self.nodes[owner].attrs.len() >= ATTRS
                || count >= TOTAL_ATTRS
                || bytes > MAX_DOCUMENT
            {
                return None;
            }
            self.nodes[owner]
                .attrs
                .push(("open".into(), Default::default()));
        } else {
            self.nodes[owner].attrs.retain(|(name, _)| name != "open");
        }
        Some((self.nodes[owner].key, open))
    }
}

#[test]
fn opening_details_keeps_the_video_provider_in_the_document_budget() {
    let mut tree = Tree::parse("<details><video></video>x</details>").unwrap();
    let owner = tree.children(tree.body).next().unwrap();
    let video = tree.children(owner).next().unwrap();
    let text = tree.nodes[video].end;
    let url = "blob:https://example.test/0123456789abcdef0123456789abcdef";
    tree.media_providers
        .insert(tree.nodes[video].key, url.into());
    tree.nodes[text].text = "x".repeat(MAX_DOCUMENT - url.len());
    assert!(tree.toggle_details(owner).is_none());
    tree.nodes[text].text.truncate(MAX_DOCUMENT - url.len() - 4);
    assert_eq!(
        tree.toggle_details(owner),
        Some((tree.nodes[owner].key, true))
    );
}
