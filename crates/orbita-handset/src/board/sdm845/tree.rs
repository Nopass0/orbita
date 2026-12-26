//! Bounded borrowed FDT walker. Only a narrow set of properties is retained.
use super::{
    super::{HEADER, nul, take, tree_size, word},
    Error, Range, Span,
};

#[derive(Default)]
pub(super) struct Fields<'a> {
    pub(super) compatible: Option<&'a [u8]>,
    pub(super) msm: Option<&'a [u8]>,
    pub(super) board: Option<&'a [u8]>,
    pub(super) address: Option<&'a [u8]>,
    pub(super) cells: Option<&'a [u8]>,
    pub(super) ranges: Option<&'a [u8]>,
    pub(super) device: Option<&'a [u8]>,
    pub(super) reg: Option<&'a [u8]>,
    pub(super) size: Option<&'a [u8]>,
    pub(super) alignment: Option<&'a [u8]>,
    pub(super) alloc: Option<&'a [u8]>,
    pub(super) width: Option<&'a [u8]>,
    pub(super) height: Option<&'a [u8]>,
    pub(super) stride: Option<&'a [u8]>,
    pub(super) format: Option<&'a [u8]>,
    pub(super) status: Option<&'a [u8]>,
}

impl<'a> Fields<'a> {
    fn add(&mut self, key: &[u8], data: &'a [u8]) -> Option<()> {
        let dest = match key {
            b"compatible" => &mut self.compatible,
            b"qcom,msm-id" => &mut self.msm,
            b"qcom,board-id" => &mut self.board,
            b"#address-cells" => &mut self.address,
            b"#size-cells" => &mut self.cells,
            b"ranges" => &mut self.ranges,
            b"device_type" => &mut self.device,
            b"reg" => &mut self.reg,
            b"size" => &mut self.size,
            b"alignment" => &mut self.alignment,
            b"alloc-ranges" => &mut self.alloc,
            b"width" => &mut self.width,
            b"height" => &mut self.height,
            b"stride" => &mut self.stride,
            b"format" => &mut self.format,
            b"status" => &mut self.status,
            _ => return Some(()),
        };
        dest.replace(data).is_none().then_some(())
    }
    fn read(bytes: &mut &'a [u8], names: &[u8]) -> Option<Self> {
        let mut fields = Self::default();
        loop {
            match word(bytes, 0)? {
                4 => {
                    take(bytes, 4)?;
                }
                3 => {
                    let property = take(bytes, 12)?;
                    let n = word(property, 4)?;
                    let table = names.get(word(property, 8)?..)?;
                    let key = nul(&table[..table.len().min(128)])?;
                    if key.is_empty() {
                        return None;
                    }
                    fields.add(key, take(bytes, n)?)?;
                }
                _ => return Some(fields),
            }
        }
    }
}

struct Tree<'a> {
    stream: &'a [u8],
    names: &'a [u8],
    reservations: &'a [u8],
}

fn region(data: &[u8], start: usize, size: usize) -> Option<Range<usize>> {
    let end = start.checked_add(size)?;
    data.get(start..end)?;
    Some(start..end)
}

fn parse(bytes: &[u8]) -> Option<Tree<'_>> {
    if tree_size(bytes)? != bytes.len() {
        return None;
    }
    let table = word(bytes, 16)?;
    let stream = region(bytes, word(bytes, 8)?, word(bytes, 36)?)?;
    let names = region(bytes, word(bytes, 12)?, word(bytes, 32)?)?;
    if table < HEADER
        || table % 8 != 0
        || stream.start % 4 != 0
        || stream.end > names.start
        || stream.start < table.checked_add(16)?
        || names.is_empty()
    {
        return None;
    }
    let mut rest = bytes.get(table..stream.start)?;
    let mut consumed = 0;
    while !rest.get(..16)?.iter().all(|v| *v == 0) {
        consumed += 16;
        rest = &rest[16..];
    }
    Some(Tree {
        stream: &bytes[stream],
        names: &bytes[names],
        reservations: &bytes[table..table + consumed],
    })
}

pub(super) fn walk(bytes: &[u8], state: &mut super::Inventory) -> Result<(), Error> {
    let Tree {
        mut stream,
        names,
        reservations,
    } = parse(bytes).ok_or(Error::Tree)?;
    for pair in reservations.chunks_exact(16) {
        state.reserve(Span::decode(pair).ok_or(Error::Reservation)?)?;
    }
    let mut entered = false;
    let mut depth = 0usize;
    let mut parent: &[u8] = b"";
    loop {
        match take(&mut stream, 4).and_then(|b| word(b, 0)).ok_or(Error::Tree)? {
            1 => {
                let name = nul(&stream[..stream.len().min(256)]).ok_or(Error::Tree)?;
                if depth >= 48
                    || depth == 0 && (entered || !name.is_empty())
                    || depth > 0 && (name.is_empty() || name.contains(&b'/'))
                {
                    return Err(Error::Tree);
                }
                take(&mut stream, name.len() + 1).ok_or(Error::Tree)?;
                let fields = Fields::read(&mut stream, names).ok_or(Error::Tree)?;
                match depth {
                    0 => state.root(&fields)?,
                    1 => {
                        state.child(name, &fields)?;
                        parent = name;
                    }
                    2 if parent == b"reserved-memory" => state.reservation(&fields)?,
                    2 if parent == b"chosen" => state.display(name, &fields)?,
                    _ => {}
                }
                entered = true;
                depth += 1;
            }
            2 if depth > 0 => depth -= 1,
            4 => {}
            9 if entered && depth == 0 && stream.is_empty() => return Ok(()),
            _ => return Err(Error::Tree),
        }
    }
}
