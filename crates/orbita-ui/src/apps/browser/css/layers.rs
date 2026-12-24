//! CSS cascade layers. First occurrence fixes sibling order, even when a
//! later stylesheet reopens a layer or adds a child of an earlier layer.
use alloc::{string::String, vec::Vec};

const MAX_LAYERS: usize = 128;
const MAX_DEPTH: usize = 12;

pub(super) type Id = u16;

struct Layer {
    scope: u16,
    name: String,
    parent: Option<Id>,
    depth: usize,
    rank: u16,
}

#[derive(Default)]
pub(super) struct Layers(Vec<Layer>, u16);

fn identifier(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii())
        && !matches!(
            name,
            "initial" | "inherit" | "revert" | "revert-layer" | "unset"
        )
}

impl Layers {
    pub fn begin(&mut self, scope: u16) {
        self.1 = scope;
    }

    pub fn register(&mut self, mut parent: Option<Id>, path: &str) -> Option<Id> {
        if path.len() > 512 || (!path.is_empty() && !path.split('.').all(identifier)) {
            return None;
        }
        for name in path.split('.') {
            if !name.is_empty()
                && let Some(index) = self
                    .0
                    .iter()
                    .position(|e| e.scope == self.1 && e.parent == parent && e.name == name)
            {
                parent = Some(index as Id);
                continue;
            }
            let depth = parent.map_or(1, |id| self.0[id as usize].depth + 1);
            if self.0.len() == MAX_LAYERS || depth > MAX_DEPTH {
                return None;
            }
            let id = self.0.len() as Id;
            self.0.push(Layer {
                scope: self.1,
                name: name.into(),
                parent,
                depth,
                rank: 0,
            });
            parent = Some(id);
        }
        parent
    }

    pub fn finish(&mut self) {
        // Children precede the parent's implicit final sublayer. Resolve
        // these ranks once, before any pointer or viewport updates.
        fn visit(all: &mut [Layer], parent: Option<Id>, rank: &mut u16) {
            for i in 0..all.len() {
                if all[i].parent == parent {
                    visit(all, Some(i as Id), rank);
                    all[i].rank = *rank;
                    *rank += 1;
                }
            }
        }
        visit(&mut self.0, None, &mut 0);
    }

    pub fn weight(&self, id: Option<Id>, important: bool) -> u64 {
        let rank = id.map_or(u16::MAX, |id| self.0[id as usize].rank);
        let order = if important { !rank } else { rank };
        u64::from(order) << 32
    }
}
