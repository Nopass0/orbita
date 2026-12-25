//! Translate the VM's checked display list while the vCPU is stopped.
//! Hardware backends borrow the single-vCPU RAM mapping directly. A
//! software backend gathers just the indicated ranges into a reusable arena.
use super::{Devices, Error};
use orbita_proto::vm::composite::*;
use std::ops::Range;

pub(super) struct Packet {
    pub header: Header,
    pub words: Range<usize>,
    pub uploads: Vec<Upload>,
}

impl Packet {
    pub fn decode(list: &[u8], size: [u32; 2]) -> Option<Self> {
        let header = Header::decode(list, size)?;
        let table = list.get(HEADER * 4..header.list_size())?;
        let mut uploads = Vec::with_capacity(header.writes as usize);
        let mut end = 0;
        for entry in table.chunks_exact(ENTRY * 4) {
            let op = Upload::decode(entry, end)?;
            end = op.target + op.source.len();
            uploads.push(op);
        }
        Some(Self {
            header,
            words: header.scene()?,
            uploads,
        })
    }

    #[cfg(any(feature = "software", test))]
    pub fn gather<E>(
        &mut self,
        arena: &mut Vec<u8>,
        mut read: impl FnMut(usize, &mut [u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut at = 0;
        for range in
            std::iter::once(&mut self.words).chain(self.uploads.iter_mut().map(|u| &mut u.source))
        {
            let next = at + range.len();
            if arena.len() < next {
                arena.resize(next, 0);
            }
            read(range.start, &mut arena[at..next])?;
            *range = at..next;
            at = next;
        }
        Ok(())
    }
}

/// Verify all shader loop bounds, tables and primitive offsets before
/// dispatch. A tile may reference only ordered 48-word instances within
/// the initial block. Lists cannot alias memory or grow without advancing.
fn valid(header: Header, words: &[u8]) -> bool {
    let count = words.len() / 4;
    if words.len() != header.bytes as usize || count < LAYERS {
        return false;
    }
    let load = |i: usize| u32::from_le_bytes(words[i * 4..i * 4 + 4].try_into().unwrap()) as usize;
    let first = load(0);
    if first < LAYERS || first > count || (first - LAYERS) % FIELDS != 0 {
        return false;
    }
    let items = (first - LAYERS) / FIELDS;
    if items > MAX_ITEMS {
        return false;
    }
    let mut cursor = first;
    let tiles = (header.groups[0] * header.groups[1]) as usize;
    for layer in 0..header.layers as usize {
        if load(layer) != cursor || cursor + tiles > count {
            return false;
        }
        let base = cursor;
        cursor += tiles;
        for index in base..base + tiles {
            let list = load(index);
            if list == 0 {
                continue;
            }
            if list != cursor || cursor >= count {
                return false;
            }
            let n = load(cursor);
            cursor += 1;
            if n == 0 || n > items || cursor + n > count {
                return false;
            }
            let mut minimum = LAYERS;
            for i in cursor..cursor + n {
                let at = load(i);
                if at < minimum || at >= first || (at - LAYERS) % FIELDS != 0 {
                    return false;
                }
                minimum = at + FIELDS;
            }
            cursor += n;
        }
    }
    cursor == count
}

impl Devices {
    pub(super) fn display_size(&self) -> [u32; 2] {
        let (w, h) = self.gpu.size();
        [w as u32, h as u32]
    }

    pub(super) fn compose(&mut self, packet: Option<Packet>, memory: &[u8]) -> Result<(), Error> {
        self.composed = false;
        let Some(renderer) = self.compositor.as_mut() else {
            return Ok(());
        };
        let Some(p) = packet else { return Ok(()) };
        let Some(scene) = memory.get(p.words) else {
            return Ok(());
        };
        if !valid(p.header, scene) || p.uploads.iter().any(|u| u.source.end > memory.len()) {
            eprintln!("Orbita VM: invalid desktop command, retaining the previous frame");
            return Ok(());
        }
        let textures = p
            .uploads
            .iter()
            .map(|u| (u.target, &memory[u.source.clone()]));
        let image = renderer.submit(
            &mut self.gpu,
            p.header,
            scene,
            textures,
            self.frame_path.is_some(),
        )?;
        if let Some(image) = image
            && let Some(path) = self.frame_path.take()
        {
            super::save_ppm(&path, (p.header.size[0], p.header.size[1]), &image)?;
        }
        if !self.seen_composition {
            self.seen_composition = true;
            let bytes: usize = p.uploads.iter().map(|u| u.source.len()).sum();
            eprintln!(
                "Orbita VM: Vulkan UI submitted {}x{} layers={} scene={} textures={bytes}",
                p.header.size[0],
                p.header.size[1],
                p.header.layers,
                scene.len()
            );
        }
        self.composed = true;
        self.published();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_proto::vm::HEAP;
    fn header() -> Header {
        Header {
            size: [15, 8],
            clear: 0xff_12_34_56,
            tile_origin: 0,
            groups: [2, 1],
            update: [0, 0, 15, 8],
            layers: 2,
            address: HEAP as u32,
            bytes: (LAYERS + FIELDS + 6) as u32 * 4,
            writes: 1,
        }
    }

    #[test]
    fn checked_lists_do_not_alias_or_overrun_storage() {
        let mut data = vec![0u32; LAYERS + FIELDS];
        data[0] = data.len() as u32;
        data[1] = data[0] + 4;
        data.extend_from_slice(&[data[0] + 2, 0, 1, LAYERS as u32, 0, 0]);
        let test = |data: &[u32]| {
            let raw: Vec<_> = data.iter().map(|v| v.to_le_bytes()).collect();
            valid(header(), raw.as_flattened())
        };
        assert!(test(&data));
        for (i, value) in [
            (0, 0),
            (0, u32::MAX),
            (1, 114),
            (112, 113),
            (114, u32::MAX),
            (114, 0),
            (115, 63),
            (115, 65),
            (115, 112),
            (116, 114),
            (117, 118),
        ] {
            let mut wrong = data.clone();
            wrong[i] = value;
            assert!(!test(&wrong), "word {i}");
        }
        assert!(!test(&data[1..]));
    }

    #[test]
    fn bounded_gather_reads_only_the_declared_data() {
        let h = header();
        let mut list = h.encode().to_vec();
        list.extend_from_slice(&[200, h.address + 2048, 16]);
        let words: Vec<_> = list.iter().map(|w| w.to_le_bytes()).collect();
        let bytes = words.as_flattened();
        assert!(Packet::decode(&bytes[..bytes.len() - 1], h.size).is_none());
        let mut p = Packet::decode(bytes, h.size).unwrap();
        let mut buf = vec![];
        let mut reads = vec![];
        p.gather(&mut buf, |from, out| {
            reads.push((from, out.len()));
            out.fill(reads.len() as u8);
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(
            reads,
            [
                (HEAP as usize, h.bytes as usize),
                (HEAP as usize + 2048, 16)
            ]
        );
        assert!(buf[p.words].iter().all(|b| *b == 1));
        assert_eq!(&buf[p.uploads[0].source.clone()], &[2; 16]);
    }
}
