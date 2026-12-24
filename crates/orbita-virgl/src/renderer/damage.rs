//! Compare the actual primitives, including atlas replacements. Tile bounds
//! are half-open. A backdrop can see two more tiles in each direction.
use super::compute::{Images, Scene, TILE, grid_bounds, packed};
use super::{Instance, Vec};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct Area(pub [usize; 4]);

impl Area {
    pub fn empty(self) -> bool {
        self.0[0] >= self.0[2] || self.0[1] >= self.0[3]
    }

    fn intersection(self, other: Self) -> Self {
        let [a, b, c, d] = self.0;
        let [x, y, r, s] = other.0;
        Self([a.max(x), b.max(y), c.min(r), d.min(s)])
    }

    fn include(&mut self, other: Self) {
        if other.empty() {
            return;
        }
        if self.empty() {
            *self = other;
            return;
        }
        let [a, b, c, d] = self.0;
        let [x, y, r, s] = other.0;
        *self = Self([a.min(x), b.min(y), c.max(r), d.max(s)]);
    }

    fn padded(self, n: usize, limit: Self) -> Self {
        if self.empty() {
            return self;
        }
        let [x, y, r, s] = self.0;
        Self([x.saturating_sub(n), y.saturating_sub(n), r + n, s + n]).intersection(limit)
    }

    pub fn pixels(self, size: [u32; 2]) -> [u32; 4] {
        let [x, y, r, s] = self.0.map(|n| n as u32 * TILE);
        [x, y, r.min(size[0]) - x, s.min(size[1]) - y]
    }

    pub fn extent(self) -> [u32; 2] {
        [
            (self.0[2] - self.0[0]) as u32,
            (self.0[3] - self.0[1]) as u32,
        ]
    }

    pub fn local(self, rect: [usize; 4]) -> [usize; 4] {
        let [x, y, _, _] = self.0;
        let [l, t, r, b] = self.intersection(Self(rect)).0;
        if l >= r || t >= b {
            return [0; 4];
        }
        [l - x, t - y, r - x, b - y]
    }
}

fn texture_changed(item: &Instance, images: &Images<'_>) -> bool {
    let dirty = match item.params[0] as u32 {
        2 => images.glyph_dirty,
        3 => images.sprite_dirty,
        _ => None,
    };
    let Some([l, t, r, b]) = dirty else {
        return false;
    };
    let [x, y, u, v] = item.uv.map(|f| f * 2048.0);
    x < r as f32 && y < b as f32 && u > l as f32 && v > t as f32
}

#[derive(Default)]
pub(super) struct History {
    size: [u32; 2],
    clear: u32,
    blur: bool,
    phases: Vec<u32>,
    current: Vec<u32>,
    items: Vec<Instance>,
}

impl History {
    pub fn reset(&mut self) {
        self.size = [0, 0];
    }

    /// Compute both the output rectangle and the larger area required to
    /// reconstruct it. Only the inner rectangle is read back and presented.
    pub fn advance(&mut self, scene: &Scene<'_>) -> (Area, Area) {
        let [w, h] = scene.size;
        let screen = Area([0, 0, w.div_ceil(TILE) as usize, h.div_ceil(TILE) as usize]);
        let clear = packed(scene.clear);
        let mut damage = Area::default();
        // Record membership, not cumulative draw counts. Inserting a caret
        // shifts every later index, but does not invalidate all the glass.
        self.current.clear();
        let mut phase = 0;
        for &(_, end, capture) in scene.batches {
            phase += u32::from(capture && scene.blur);
            self.current.resize(end.min(scene.instances.len()), phase);
        }
        self.current.resize(scene.instances.len(), 0);
        if self.size != scene.size
            || self.clear != clear
            || self.blur != scene.blur
            || scene.images.changed
        {
            damage = screen;
        } else {
            let old = &self.items;
            let new = scene.instances;
            let len = old.len().min(new.len());
            let same = |a: usize, b: usize| self.phases[a] == self.current[b] && old[a] == new[b];
            let prefix = (0..len).take_while(|i| same(*i, *i)).count();
            let tail = (0..len - prefix)
                .take_while(|i| same(old.len() - i - 1, new.len() - i - 1))
                .count();
            let before = &old[prefix..old.len() - tail];
            let after = &new[prefix..new.len() - tail];
            if old.len() == new.len() {
                for (index, (a, b)) in before.iter().zip(after).enumerate() {
                    if !same(index + prefix, index + prefix) {
                        damage.include(Area(grid_bounds(a, scene.size)));
                        damage.include(Area(grid_bounds(b, scene.size)));
                    }
                }
            } else {
                for item in before.iter().chain(after) {
                    damage.include(Area(grid_bounds(item, scene.size)));
                }
            }
            for item in new {
                if texture_changed(item, &scene.images) {
                    damage.include(Area(grid_bounds(item, scene.size)));
                }
            }
            // Upload new but currently invisible atlas entries too. They can
            // be referenced by a later frame with no dirty rectangle.
            if damage.empty()
                && (scene.images.glyph_dirty.is_some() || scene.images.sprite_dirty.is_some())
            {
                damage = Area([0, 0, 1, 1]);
            }
        }
        self.size = scene.size;
        self.clear = clear;
        self.blur = scene.blur;
        core::mem::swap(&mut self.phases, &mut self.current);
        self.items.clear();
        self.items.extend_from_slice(scene.instances);
        if damage.empty() || damage == screen || !scene.blur {
            return (damage, damage);
        }
        // A changed tile may affect glass on top of it. In reverse order
        // each glass region needs unchanged neighbors from its own input.
        // Refraction reaches beyond the usual four-tap reconstruction
        // footprint. Use the maximum of c*(2.2-1.2*c) on [0,1].
        let radius = |i: &Instance| if i.params[2] > 0. {
            2 + (libm::ceilf(i.extra[2].clamp(0., 8192.) * 1.01 / TILE as f32) as usize)
        } else { 2 };
        for item in scene.instances.iter().filter(|i| i.params[0] == 4.0) {
            let rect = Area(grid_bounds(item, scene.size));
            damage.include(rect.intersection(damage.padded(radius(item), screen)));
        }
        let mut sample = damage;
        for item in scene.instances.iter().rev().filter(|i| i.params[0] == 4.0) {
            let rect = Area(grid_bounds(item, scene.size));
            sample.include(rect.intersection(sample).padded(radius(item), screen));
        }
        (damage, sample)
    }
}
