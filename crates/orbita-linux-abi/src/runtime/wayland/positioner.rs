//! xdg_positioner v1. All calculations are relative to window geometry,
//! including for a submenu whose parent is itself a popup.
use super::{Request, Result};

#[derive(Default)]
pub(super) struct Positioner {
    size: Option<[i32; 2]>,
    rect: Option<[i32; 4]>,
    anchor: [i32; 2],
    gravity: [i32; 2],
    rules: u32,
    offset: [i32; 2],
}

fn edges(value: u32) -> Result<[i32; 2]> {
    const EDGES: [[i32; 2]; 9] = [
        [0, 0],
        [0, -1],
        [0, 1],
        [-1, 0],
        [1, 0],
        [-1, -1],
        [-1, 1],
        [1, -1],
        [1, 1],
    ];
    EDGES
        .get(value as usize)
        .copied()
        .ok_or("invalid positioner edge")
}

impl Positioner {
    pub(super) fn request(&mut self, r: &mut Request<'_>) -> Result<bool> {
        match r.opcode {
            0 => return Ok(false),
            1 => {
                let (w, h) = (r.word()? as i32, r.word()? as i32);
                if w <= 0 || h <= 0 {
                    return Err("invalid positioner size");
                }
                self.size = Some([w, h]);
            }
            2 => {
                let (x, y) = (r.word()? as i32, r.word()? as i32);
                let (w, h) = (r.word()? as i32, r.word()? as i32);
                if w < 0 || h < 0 {
                    return Err("invalid anchor rectangle");
                }
                self.rect = Some([x, y, w, h]);
            }
            3 => self.anchor = edges(r.word()?)?,
            4 => self.gravity = edges(r.word()?)?,
            5 => {
                let mask = r.word()?;
                if mask & !63 != 0 {
                    return Err("invalid positioner constraints");
                }
                self.rules = mask;
            }
            6 => self.offset = [r.word()? as i32, r.word()? as i32],
            _ => return Err("unsupported positioner request"),
        }
        Ok(true)
    }

    /// Capture the final configuration now. Changes or destruction of
    /// the positioner must never affect an existing popup. Bounds are
    /// expressed in the immediate parent's coordinate space.
    pub(super) fn place(&self, parent: [i64; 2], extent: (u32, u32)) -> Result<[i32; 4]> {
        let rect = self.rect.ok_or("missing anchor rectangle")?;
        let size = self.size.ok_or("missing positioner size")?;
        let mut result = [0; 4];
        for axis in 0..2 {
            let lo = -parent[axis];
            let hi = lo + i64::from([extent.0, extent.1][axis]);
            let length = i64::from(size[axis]);
            let span = i64::from(rect[axis + 2]);
            let origin = |sign: i32| {
                let anchor = i64::from(sign * self.anchor[axis] + 1) * span / 2;
                let gravity = i64::from(1 - sign * self.gravity[axis]) * length / 2;
                i64::from(rect[axis]) + anchor - gravity + i64::from(self.offset[axis])
            };
            let fits = |x| lo <= x && x + length <= hi;
            let rules = self.rules >> axis;
            let mut x = origin(1);
            let mut len = length;
            if !fits(x) && rules & 4 != 0 && fits(origin(-1)) {
                x = origin(-1);
            }
            if !fits(x) && rules & 1 != 0 {
                x = x.clamp(lo.min(hi - length), lo.max(hi - length));
            }
            if !fits(x) && rules & 16 != 0 {
                let start = x.max(lo);
                let end = (x + length).min(hi);
                if start < end {
                    x = start;
                    len = end - start;
                }
            }
            result[axis] = i32::try_from(x).map_err(|_| "popup origin overflow")?;
            result[axis + 2] = len as i32;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Word, event};
    use super::*;
    use alloc::vec::Vec;

    fn update(p: &mut Positioner, op: u16, words: &[u32]) -> Result<bool> {
        let mut bytes = Vec::new();
        let args: Vec<_> = words.iter().copied().map(Word).collect();
        event(&mut bytes, 10, op, &args)?;
        let (mut r, _) = Request::read(&bytes)?.unwrap();
        let keep = p.request(&mut r)?;
        r.done()?;
        Ok(keep)
    }

    #[test]
    fn positioner_flips_then_slides_then_resizes_in_parent_coordinates() {
        let mut p = Positioner::default();
        update(&mut p, 1, &[4, 6]).unwrap();
        update(&mut p, 2, &[8, 1, 2, 2]).unwrap();
        update(&mut p, 3, &[8]).unwrap();
        update(&mut p, 4, &[8]).unwrap();
        assert_eq!(p.place([0, 0], (10, 8)), Ok([10, 3, 4, 6]));
        update(&mut p, 5, &[15]).unwrap();
        assert_eq!(p.place([0, 0], (10, 8)), Ok([4, 2, 4, 6]));
        update(&mut p, 5, &[63]).unwrap();
        assert_eq!(p.place([2, 1], (10, 4)), Ok([4, -1, 4, 4]));
        update(&mut p, 6, &[(-3i32) as u32, 0]).unwrap();
        update(&mut p, 5, &[16]).unwrap();
        assert_eq!(p.place([0, 0], (10, 8)), Ok([7, 3, 3, 6]));
    }

    #[test]
    fn positioner_rejects_incomplete_truncated_or_overflowed_placements() {
        let mut p = Positioner::default();
        assert!(p.place([0, 0], (8, 8)).is_err());
        for (op, args) in [
            (1, &[0, 1][..]),
            (2, &[1, 2, u32::MAX, 1]),
            (3, &[9]),
            (4, &[9]),
            (5, &[64]),
            (6, &[1]),
            (7, &[]),
        ] {
            assert!(update(&mut p, op, args).is_err());
        }
        update(&mut p, 1, &[10, 20]).unwrap();
        assert!(p.place([0, 0], (1, 1)).is_err());
        update(&mut p, 2, &[i32::MAX as u32, 0, 0, 0]).unwrap();
        update(&mut p, 6, &[42, 0]).unwrap();
        assert!(p.place([0, 0], (1024, 512)).is_err());
        assert!(!update(&mut p, 0, &[]).unwrap());
    }
}
