//! Exact opaque linear gradients on a horizontal or vertical axis. Angles
//! expressed in degrees sometimes yield a tiny nonzero sine or cosine after
//! conversion to f32. Never round an angle or move a stop to gain speed.
use super::{Destination, Rows, Instance, Rect, math, pack, paint_at};

/// Compare the exact interpolation branch of two samples. Over one branch
/// each channel is monotone. If its packed endpoints agree, all the bytes
/// between them are the same. Crossing a stop always takes the general path.
fn branch(inst: &Instance, x: f32, y: f32) -> bool {
    let (left, top) = (inst.grad0[1], inst.grad0[2]);
    let (dx, dy) = (inst.grad1[0] - left, inst.grad1[1] - top);
    let length = math::max(dx * dx + dy * dy, 1e-6);
    let at = ((x - left) * dx + (y - top) * dy) / length;
    math::max(at, 0.) <= inst.grad0[3]
}

#[inline]
fn sample(inst: &Instance, x: usize, y: usize) -> u32 {
    pack(paint_at(inst, x as f32 + 0.5, y as f32 + 0.5))
}

fn constant(inst: &Instance, start: (usize, usize), end: (usize, usize), pixel: u32) -> bool {
    let arm = |(x, y): (usize, usize)| branch(inst, x as f32 + 0.5, y as f32 + 0.5);
    pixel == sample(inst, end.0, end.1) && arm(start) == arm(end)
}

pub(super) fn fill(
    inst: &Instance,
    core: Rect,
    target: &mut (impl Destination + ?Sized),
    rows: Rows,
) -> bool {
    if inst.grad0[0] != 1.
        || inst.color0[3] != 1.
        || inst.color1[3] != 1.
        || inst.color2[3] != 1.
        || core.w < 8.
        || core.h < 8.
    {
        return false;
    }
    let dx = (inst.grad1[0] - inst.grad0[1]).abs();
    let dy = (inst.grad1[1] - inst.grad0[2]).abs();
    if dx.min(dy) > dx.max(dy) * 0.00001 || !dx.is_finite() || !dy.is_finite() {
        return false;
    }
    let (left, top) = (core.x as usize, core.y as usize);
    let (right, bottom) = (core.right() as usize, core.bottom() as usize);
    if left >= right || top >= bottom {
        return false;
    }
    if dx <= dy {
        for y in top..bottom {
            let color = sample(inst, left, y);
            let row = &mut target[rows.at(y) + left..rows.at(y) + right];
            if dx == 0. || constant(inst, (left, y), (right - 1, y), color) {
                row.fill(color);
            } else {
                for (x, dst) in (left..right).zip(row) {
                    *dst = sample(inst, x, y);
                }
            }
        }
    } else {
        // Limit scratch to 512 bytes per raster worker. A bit marks any
        // exceptional column which needs individual paint samples.
        let mut ramp = [0; 128];
        for x in (left..right).step_by(ramp.len()) {
            let n = (right - x).min(ramp.len());
            let mut exceptions = 0u128;
            for (i, pixel) in ramp[..n].iter_mut().enumerate() {
                *pixel = sample(inst, x + i, top);
                if dy != 0. && !constant(inst, (x + i, top), (x + i, bottom - 1), *pixel) {
                    exceptions |= 1 << i;
                }
            }
            for y in top..bottom {
                let row = &mut target[rows.at(y) + x..rows.at(y) + x + n];
                row.copy_from_slice(&ramp[..n]);
                let mut remaining = exceptions;
                while remaining != 0 {
                    let at = remaining.trailing_zeros() as usize;
                    row[at] = sample(inst, x + at, y);
                    remaining &= remaining - 1;
                }
            }
        }
    }
    true
}

#[cfg(test)]
mod tests;
