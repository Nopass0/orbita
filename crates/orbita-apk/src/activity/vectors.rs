//! Mutable float arrays belong to a single Activity. SensorEvent.values
//! remains a read-only callback handle; clone or copy takes an owned
//! snapshot only after the event has passed foreground and owner checks.
use super::*;
use crate::dex::VectorOp;
use core::ops::Range;

mod geometry;
#[cfg(test)]
mod tests;

const SLOTS: usize = 24;
const MAX_LEN: usize = 128;

#[derive(Default, Clone)]
pub(super) struct Store {
    cells: Vec<Vec<f32>>,
}

fn index(v: Value) -> Result<usize> {
    usize::try_from(v.int()?).map_err(|_| Bad)
}

fn bounds(start: Value, count: usize, length: usize) -> Result<Range<usize>> {
    let first = index(start)?;
    let end = first
        .checked_add(count)
        .filter(|&n| n <= length)
        .ok_or(Bad)?;
    Ok(first..end)
}

impl Store {
    // Do not recycle any live field or current callback register. Nested
    // methods share this event budget. Unpublished scratch slots may be
    // reused only when a new event starts, after the old stack is gone.
    pub(super) fn mark(&self, fields: &[Value]) -> Result<u32> {
        let mut mask = 0;
        if !self.cells.is_empty() {
            for &v in fields {
                if let Value::Floats(id) = v {
                    self.get(id)?;
                    mask |= 1 << id;
                }
            }
        }
        Ok(mask)
    }

    pub(super) fn get(&self, id: u8) -> Result<&[f32]> {
        self.cells
            .get(usize::from(id))
            .map(Vec::as_slice)
            .ok_or(Bad)
    }

    fn output(&mut self, id: u8) -> Result<&mut [f32]> {
        self.cells
            .get_mut(usize::from(id))
            .map(Vec::as_mut_slice)
            .ok_or(Bad)
    }

    pub(super) fn allocate(&mut self, n: Value, b: &mut Budget) -> Result<Value> {
        let len = index(n)?;
        let slot = b.vectors.trailing_ones() as usize;
        if len > MAX_LEN || slot >= SLOTS {
            return Err(Error::Budget);
        }
        b.charge(len * 4)?;
        if slot == self.cells.len() {
            self.cells.push(Vec::new());
        }
        let buf = self.cells.get_mut(slot).ok_or(Bad)?;
        buf.clear();
        buf.resize(len, 0.);
        b.vectors |= 1 << slot;
        Ok(Value::Floats(slot as u8))
    }

    pub(super) fn put(&mut self, id: u8, at: Value, bits: Value) -> Result<()> {
        *self.output(id)?.get_mut(index(at)?).ok_or(Bad)? = f32::from_bits(bits.int()? as u32);
        Ok(())
    }

    fn values<'a>(&'a self, v: Value, b: &'a Budget) -> Result<&'a [f32]> {
        match v {
            Value::Floats(id) => self.get(id),
            Value::SensorValues => Ok(b.sensor.as_ref().ok_or(Bad)?.values()),
            _ => Err(Bad),
        }
    }

    fn triple(&self, v: Value, b: &Budget) -> Result<[f32; 3]> {
        self.values(v, b)?
            .get(..3)
            .ok_or(Bad)?
            .try_into()
            .map_err(|_| Bad)
    }

    fn matrix(&self, v: Value) -> Result<Option<u8>> {
        match v {
            Value::Int(0) => Ok(None),
            Value::Floats(id) => {
                geometry::stride(self.get(id)?.len())?;
                Ok(Some(id))
            }
            _ => Err(Bad),
        }
    }

    pub(super) fn run(
        &mut self,
        op: VectorOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use Value::{Floats, Int};
        use VectorOp::*;
        let value = match (op, args) {
            (Clone, &[source]) => {
                let src = self.values(source, b)?;
                let n = src.len();
                let mut copy = [0.; MAX_LEN];
                copy[..n].copy_from_slice(src);
                let Floats(slot) = self.allocate(Int(n as i32), b)? else {
                    return Err(Bad);
                };
                self.output(slot)?.copy_from_slice(&copy[..n]);
                Floats(slot)
            }
            (Copy, &[src, from, dst, to, count]) => {
                let n = index(count)?;
                let width = match src {
                    Value::Bytes(_) => 1,
                    Value::Chars(_) => 2,
                    _ => 4,
                };
                b.charge(n.checked_mul(width).ok_or(Error::Budget)?)?;
                match (src, dst) {
                    (Value::Bytes(i), Value::Bytes(j)) => {
                        copy(&mut b.bytes, i, from, j, to, n)?;
                    }
                    (Value::IntArray(i), Value::IntArray(j)) => {
                        copy(&mut b.int_arrays, i, from, j, to, n)?;
                    }
                    (Value::Chars(i), Value::Chars(j)) => {
                        copy(&mut b.chars, i, from, j, to, n)?;
                    }
                    (Floats(i), Floats(j)) => copy(&mut self.cells, i, from, j, to, n)?,
                    (Value::SensorValues, Floats(j)) => {
                        let src = b.sensor.as_ref().ok_or(Bad)?.values();
                        let dst = self.output(j)?;
                        let from = bounds(from, n, src.len())?;
                        let to = bounds(to, n, dst.len())?;
                        dst[to].copy_from_slice(&src[from]);
                    }
                    _ => return Err(Bad),
                }
                return Ok(None);
            }
            (Rotation, &[r, i, gravity, magnetic]) => {
                let rotation = self.matrix(r)?;
                let dip = self.matrix(i)?;
                let a = self.triple(gravity, b)?;
                let m = self.triple(magnetic, b)?;
                let Some((east_north_up, inclination)) = geometry::basis(a, m) else {
                    return Ok(Some(Int(0)));
                };
                if let Some(id) = rotation {
                    geometry::write(self.output(id)?, east_north_up)?;
                }
                if let Some(id) = dip {
                    geometry::write(self.output(id)?, inclination)?;
                }
                Int(1)
            }
            (Orientation, &[matrix, Floats(out)]) => {
                let angles = geometry::angles(self.values(matrix, b)?)?;
                self.output(out)?
                    .get_mut(..3)
                    .ok_or(Bad)?
                    .copy_from_slice(&angles);
                Floats(out)
            }
            (Inclination, &[matrix]) => {
                Int(geometry::inclination(self.values(matrix, b)?)?.to_bits() as i32)
            }
            _ => return Err(Bad),
        };
        Ok(Some(value))
    }
}

fn copy<T: Copy>(
    slots: &mut [Vec<T>],
    i: u8,
    from: Value,
    j: u8,
    to: Value,
    n: usize,
) -> Result<()> {
    let (i, j) = (usize::from(i), usize::from(j));
    let from = bounds(from, n, slots.get(i).ok_or(Bad)?.len())?;
    let to = bounds(to, n, slots.get(j).ok_or(Bad)?.len())?;
    if i == j {
        slots[i].copy_within(from, to.start);
    } else {
        let [src, dst] = slots.get_disjoint_mut([i, j]).map_err(|_| Bad)?;
        dst[to].copy_from_slice(&src[from]);
    }
    Ok(())
}
