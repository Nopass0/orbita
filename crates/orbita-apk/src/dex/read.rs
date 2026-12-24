use super::*;
use Error::Dex as Bad;
use alloc::{collections::BTreeMap, format};
use sha1::{Digest, Sha1};

struct File<'a>(&'a [u8]);
impl<'a> File<'a> {
    fn at(&self, p: usize, n: usize) -> Result<&'a [u8]> {
        self.0.get(p..p.checked_add(n).ok_or(Bad)?).ok_or(Bad)
    }
    fn u16(&self, p: usize) -> Result<usize> {
        let b = self.at(p, 2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]) as usize)
    }
    fn word(&self, p: usize) -> Result<usize> {
        let b = self.at(p, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }
    fn leb(&self, p: &mut usize) -> Result<usize> {
        let mut value = 0;
        for shift in [0, 7, 14, 21, 28] {
            let byte = *self.0.get(*p).ok_or(Bad)? as usize;
            if shift == 28 && byte >= 16 {
                return Err(Bad);
            }
            *p += 1;
            value |= (byte & 127) << shift;
            if byte < 128 {
                return Ok(value);
            }
        }
        Err(Bad)
    }
    fn section(
        &self,
        p: usize,
        width: usize,
        limit: usize,
    ) -> Result<core::iter::StepBy<core::ops::Range<usize>>> {
        let count = self.word(p)?;
        if count > limit {
            return Err(Error::Limit);
        }
        let start = self.word(p + 4)?;
        if (count == 0 && start != 0) || (count > 0 && (start < 112 || start % 4 != 0)) {
            return Err(Bad);
        }
        self.at(start, count * width)?;
        Ok((start..start + count * width).step_by(width))
    }
    fn data(&self, p: usize, align: usize) -> Result<usize> {
        if p < self.word(108)? || p >= self.0.len() || p % align != 0 {
            return Err(Bad);
        }
        Ok(p)
    }
    fn string(&self, offset: usize) -> Result<String> {
        let mut p = self.data(offset, 1)?;
        let units = self.leb(&mut p)?;
        if units > 1024 {
            return Err(Error::Limit);
        }
        // Dalvik modified UTF-8 stores UTF-16 surrogate units separately.
        let mut chars = Vec::with_capacity(units);
        for _ in 0..units {
            let b = *self.0.get(p).ok_or(Bad)?;
            p += 1;
            let continuation = |index| -> Result<u16> {
                match self.0.get(index) {
                    Some(&(b @ 0x80..=0xbf)) => Ok(u16::from(b & 63)),
                    _ => Err(Bad),
                }
            };
            let ch = match b {
                1..=127 => u16::from(b),
                0xc0..=0xdf => {
                    let ch = (u16::from(b & 31) << 6) | continuation(p)?;
                    p += 1;
                    if ch < 128 && ch != 0 {
                        return Err(Bad);
                    }
                    ch
                }
                0xe0..=0xef => {
                    let ch =
                        (u16::from(b & 15) << 12) | (continuation(p)? << 6) | continuation(p + 1)?;
                    p += 2;
                    if ch < 2048 {
                        return Err(Bad);
                    }
                    ch
                }
                _ => return Err(Bad),
            };
            chars.push(ch);
        }
        if self.0.get(p) != Some(&0) {
            return Err(Bad);
        }
        String::from_utf16(&chars).map_err(|_| Bad)
    }
    fn check(&self) -> Result<()> {
        let bytes = self.0;
        if bytes.len() < 112
            || bytes.len() > 4 * 1024 * 1024
            || !bytes.starts_with(b"dex\n")
            || self.word(32)? != bytes.len()
            || self.word(36)? != 112
            || self.word(40)? != 0x12345678
            || self.word(108)?.checked_add(self.word(104)?) != Some(bytes.len())
            || self.word(108)? < 112
            || self.word(108)? % 4 != 0
        {
            return Err(Bad);
        }
        if !matches!(
            &bytes[4..8],
            b"035\0" | b"037\0" | b"038\0" | b"039\0" | b"040\0"
        ) {
            return Err(Error::Version);
        }
        // These two Android file-format checks detect corruption. Publisher
        // trust is independent and is never inferred from a DEX checksum.
        if adler2::adler32_slice(&bytes[12..]) != self.word(8)? as u32
            || Sha1::digest(&bytes[32..])[..] != bytes[12..32]
        {
            return Err(Error::Integrity);
        }
        if self.word(96)? != 1 || self.word(44)? != 0 || self.word(48)? != 0 {
            return Err(Error::Version);
        }
        let mut end = 112;
        for (pos, width, limit) in [
            (56, 4, 2048),
            (64, 4, 512),
            (72, 12, 512),
            (80, 8, 128),
            (88, 8, 512),
            (96, 32, 1),
        ] {
            let mut r = self.section(pos, width, limit)?;
            if let Some(start) = r.next() {
                if start < end {
                    return Err(Bad);
                }
                end = start + (r.len() + 1) * width;
            }
        }
        if end > self.word(108)? {
            return Err(Bad);
        }
        self.data(self.word(52)?, 4)?;
        Ok(())
    }
}

struct Body {
    code: usize,
    access: usize,
}

impl Program {
    pub(crate) fn parse(bytes: &[u8], launcher: &str) -> Result<Self> {
        let d = File(bytes);
        d.check()?;
        let mut strings = Vec::new();
        let mut total = 0;
        for p in d.section(56, 4, 2048)? {
            let s = d.string(d.word(p)?)?;
            total += s.len();
            if total > 256 * 1024 {
                return Err(Error::Limit);
            }
            strings.push(s);
        }
        let string = |i: usize| strings.get(i).map(String::as_str).ok_or(Bad);
        let mut types = Vec::new();
        for p in d.section(64, 4, 512)? {
            let descriptor = string(d.word(p)?)?;
            if descriptor.is_empty()
                || descriptor.len() > 256
                || descriptor.chars().any(char::is_control)
            {
                return Err(Bad);
            }
            types.push(descriptor);
        }
        let class = |i: usize| types.get(i).copied().ok_or(Bad);
        let mut protos = Vec::new();
        for p in d.section(72, 12, 512)? {
            string(d.word(p)?)?;
            let result = class(d.word(p + 4)?)?;
            let mut descriptor = String::from("(");
            let mut count = 0;
            let start = d.word(p + 8)?;
            if start != 0 {
                let at = d.data(start, 4)?;
                count = d.word(at)?;
                if count > 5 {
                    return Err(Error::Version);
                }
                for i in 0..count {
                    let ty = class(d.u16(at + 4 + i * 2)?)?;
                    if matches!(ty, "D" | "J" | "V") {
                        return Err(Error::Version);
                    }
                    descriptor.push_str(ty);
                }
            }
            descriptor.push(')');
            descriptor.push_str(result);
            if descriptor.len() > 512 {
                return Err(Error::Limit);
            }
            protos.push(Proto {
                descriptor,
                count: count as u8,
            });
        }
        let def = d.word(100)?;
        let owner = d.word(def)?;
        if class(owner)? != format!("L{};", launcher.replace('.', "/"))
            || class(d.word(def + 8)?)? != ACTIVITY
        {
            return Err(Error::Framework);
        }
        let interfaces = d.word(def + 12)?;
        let (mut has_click, mut has_change) = (false, false);
        if interfaces != 0 {
            d.data(interfaces, 4)?;
            let count = d.word(interfaces)?;
            if !(1..=2).contains(&count) {
                return Err(Error::Framework);
            }
            for i in 0..count {
                match class(d.u16(interfaces + 4 + 2 * i)?)? {
                    LISTENER if !has_click => has_click = true,
                    CHECKED_LISTENER if !has_change => has_change = true,
                    _ => return Err(Error::Framework),
                }
            }
        }
        if d.word(def + 28)? != 0 {
            return Err(Error::Version);
        }
        let mut fields = Vec::new();
        for p in d.section(80, 8, 128)? {
            if d.u16(p)? != owner {
                return Err(Error::Framework);
            }
            string(d.word(p + 4)?)?;
            fields.push(match class(d.u16(p + 2)?)? {
                "I" | "Z" => Field::Int,
                TEXT | BUTTON | EDIT | CHECKBOX | SWITCH | COMPOUND | LAYOUT | VIEW => Field::View,
                STRING | CHAR_SEQUENCE => Field::String,
                _ => return Err(Error::Framework),
            });
        }
        let mut methods = Vec::new();
        for p in d.section(88, 8, 512)? {
            let m = Ref {
                class: d.u16(p)?,
                name: d.word(p + 4)?,
                signature: d.u16(p + 2)?,
            };
            class(m.class)?;
            string(m.name)?;
            protos.get(m.signature).ok_or(Bad)?;
            methods.push(m);
        }

        let mut p = d.data(d.word(def + 24)?, 1)?;
        let (static_fields, instance_fields, direct, virtual_count) = (
            d.leb(&mut p)?,
            d.leb(&mut p)?,
            d.leb(&mut p)?,
            d.leb(&mut p)?,
        );
        if static_fields != 0
            || instance_fields != fields.len()
            || direct > 128
            || virtual_count > 128
        {
            return Err(Error::Version);
        }
        for index in 0..instance_fields {
            if d.leb(&mut p)? != usize::from(index != 0) || d.leb(&mut p)? & 8 != 0 {
                return Err(Bad);
            }
        }
        let mut bodies = BTreeMap::new();
        for count in [direct, virtual_count] {
            let mut index = 0usize;
            for _ in 0..count {
                index = index.checked_add(d.leb(&mut p)?).ok_or(Bad)?;
                let access = d.leb(&mut p)?;
                let code = d.leb(&mut p)?;
                if methods.get(index).ok_or(Bad)?.class != owner || access & 0x520 != 0 || code == 0
                {
                    return Err(Error::Framework);
                }
                d.data(code, 4)?;
                if bodies.insert(index, Body { code, access }).is_some() {
                    return Err(Bad);
                }
            }
        }
        let mut targets = Vec::new();
        let (mut init, mut create, mut click, mut change) = (None, None, None, None);
        for (i, m) in methods.iter().enumerate() {
            let name = string(m.name)?;
            let proto = &protos[m.signature];
            let Some(body) = bodies.get(&i) else {
                targets.push(Target::framework(
                    class(m.class)?,
                    m.class == owner,
                    name,
                    proto,
                )?);
                continue;
            };
            let is_static = body.access & 8 != 0;
            let argc = proto.count + u8::from(!is_static);
            if argc > 5 || name == "<clinit>" {
                return Err(Error::Version);
            }
            let special = match (name, proto.descriptor.as_str()) {
                ("<init>", "()V") => Some(&mut init),
                ("onCreate", BUNDLE) => Some(&mut create),
                ("onClick", ONE_VIEW) if has_click => Some(&mut click),
                ("onCheckedChanged", ONE_CHANGE) if has_change => Some(&mut change),
                _ => None,
            };
            if let Some(role) = special
                && (is_static || role.replace(i).is_some())
            {
                return Err(Bad);
            }
            targets.push(Target {
                call: Call::Local(i),
                argc,
                is_static,
                returns: !proto.descriptor.ends_with(")V"),
            });
        }
        if has_click != click.is_some() || has_change != change.is_some() {
            return Err(Error::Framework);
        }
        let mut compiled: Vec<Option<Method>> = (0..methods.len()).map(|_| None).collect();
        let mut total_words = 0usize;
        for (i, body) in bodies {
            let p = body.code;
            let registers = d.u16(p)?;
            let params = d.u16(p + 2)?;
            let outs = d.u16(p + 4)?;
            let count = d.word(p + 12)?;
            if d.u16(p + 6)? != 0 || outs > 5 || registers > MAX_REGISTERS {
                return Err(Error::Version);
            }
            if params != usize::from(targets[i].argc) || params > registers || count == 0 {
                return Err(Bad);
            }
            total_words = total_words.checked_add(count).ok_or(Error::Limit)?;
            if total_words > 32768 {
                return Err(Error::Limit);
            }
            let code = d.at(p + 16, count * 2)?;
            let ops = code::Compiler {
                words: code,
                registers: registers as u8,
                outs: outs as u8,
                types: &types,
                targets: &targets,
                fields: &fields,
                strings: &strings,
                returns: targets[i].returns,
            }
            .compile()?;
            compiled[i] = Some(Method {
                registers: registers as u8,
                params: params as u8,
                ops,
            });
        }
        Ok(Self {
            strings,
            fields,
            methods: compiled,
            resources: Default::default(),
            init: init.ok_or(Bad)?,
            create: create.ok_or(Error::Launcher)?,
            click,
            change,
        })
    }
}
