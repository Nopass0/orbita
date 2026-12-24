//! Big-endian class-file reader. All references resolve inside the immutable
//! class file. No dynamic linking, class loading or reflection is available.
use super::{
    Error, MAX_CLASS, Result,
    code::{self, Op},
};
use Error::Class as Bad;
use alloc::vec::Vec;

pub(super) const MAX_LOCALS: usize = 64;
pub(super) const MAX_STACK: usize = 64;
pub(super) const MAX_ARGS: usize = 8;
pub(super) const BUILDER: &str = "java/lang/StringBuilder";

pub(super) struct Reader<'a>(pub &'a [u8]);
impl<'a> Reader<'a> {
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (v, rest) = self.0.split_at_checked(n).ok_or(Bad)?;
        self.0 = rest;
        Ok(v)
    }
    pub fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn short(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(
            self.take(2)?.try_into().map_err(|_| Bad)?,
        ))
    }
    pub fn word(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(
            self.take(4)?.try_into().map_err(|_| Bad)?,
        ))
    }
    fn count(&mut self, limit: usize) -> Result<usize> {
        let n = usize::from(self.short()?);
        if n > limit { Err(Error::Limit) } else { Ok(n) }
    }
    fn block(&mut self) -> Result<&'a [u8]> {
        let length = self.word()? as usize;
        self.take(length)
    }
    fn done(&self) -> Result<()> {
        if self.0.is_empty() { Ok(()) } else { Err(Bad) }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Constant<'a> {
    Zero,
    Utf(&'a str),
    Number(i32),
    Text(u16),
    Class(u16),
    Member(u8, u16, u16),
    Name(u16, u16),
    Handle(u8, u16),
    Dynamic(u16, u16),
}

pub(super) struct Pool<'a>(Vec<Constant<'a>>);
impl<'a> Pool<'a> {
    #[cfg(test)]
    pub fn empty() -> Self {
        Self(Vec::new())
    }
    fn read(r: &mut Reader<'a>) -> Result<Self> {
        use Constant::*;
        let n = r.count(2048)?;
        if n < 2 {
            return Err(Bad);
        }
        let mut data = Vec::with_capacity(n);
        data.push(Zero);
        for _ in 1..n {
            let tag = r.byte()?;
            let item = match tag {
                1 => {
                    let n = r.count(4096)?;
                    // Standard UTF-8 subset of class-file modified UTF-8.
                    let s = core::str::from_utf8(r.take(n)?).map_err(|_| Error::Unsupported)?;
                    if s.chars().any(|ch| ch == '\0' || ch.len_utf16() != 1) {
                        return Err(Error::Unsupported);
                    }
                    Utf(s)
                }
                3 => Number(r.word()? as i32),
                7 => Class(r.short()?),
                8 => Text(r.short()?),
                9 | 10 => Member(tag, r.short()?, r.short()?),
                12 => Name(r.short()?, r.short()?),
                15 => Handle(r.byte()?, r.short()?),
                18 => Dynamic(r.short()?, r.short()?),
                _ => return Err(Error::Unsupported),
            };
            data.push(item)
        }
        let pool = Self(data);
        for item in &pool.0 {
            match *item {
                Text(i) | Class(i) => {
                    pool.utf(i)?;
                }
                Member(_, owner, member) => {
                    pool.class(owner)?;
                    pool.name(member)?;
                }
                Name(name, descriptor) => {
                    pool.utf(name)?;
                    pool.utf(descriptor)?;
                }
                Handle(6, method) => {
                    pool.member(method, 10)?;
                }
                Handle(..) => return Err(Error::Unsupported),
                Dynamic(_, member) => {
                    pool.name(member)?;
                }
                _ => {}
            }
        }
        Ok(pool)
    }
    pub fn item(&self, index: u16) -> Result<Constant<'a>> {
        self.0.get(usize::from(index)).copied().ok_or(Bad)
    }
    pub fn utf(&self, index: u16) -> Result<&'a str> {
        match self.item(index)? {
            Constant::Utf(s) => Ok(s),
            _ => Err(Bad),
        }
    }
    pub fn class(&self, index: u16) -> Result<&'a str> {
        match self.item(index)? {
            Constant::Class(s) => self.utf(s),
            _ => Err(Bad),
        }
    }
    pub fn name(&self, index: u16) -> Result<(&'a str, &'a str)> {
        match self.item(index)? {
            Constant::Name(n, d) => Ok((self.utf(n)?, self.utf(d)?)),
            _ => Err(Bad),
        }
    }
    pub fn member(&self, index: u16, kind: u8) -> Result<(&'a str, &'a str, &'a str)> {
        let Constant::Member(tag, class, id) = self.item(index)? else {
            return Err(Bad);
        };
        if kind != tag {
            return Err(Bad);
        }
        let (name, descriptor) = self.name(id)?;
        Ok((self.class(class)?, name, descriptor))
    }
    fn attributes(&self, r: &mut Reader<'a>, wanted: &str) -> Result<Option<&'a [u8]>> {
        let mut selected = None;
        for _ in 0..r.count(64)? {
            let key = self.utf(r.short()?)?;
            let bytes = r.block()?;
            if key == wanted && selected.replace(bytes).is_some() {
                return Err(Bad);
            }
        }
        Ok(selected)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Type {
    Int,
    Str,
    Args,
    Ints,
    Void,
}
impl Type {
    fn parse(s: &mut &str) -> Result<Self> {
        for (prefix, kind) in [
            ("I", Self::Int),
            ("Ljava/lang/String;", Self::Str),
            ("[Ljava/lang/String;", Self::Args),
            ("[I", Self::Ints),
            ("V", Self::Void),
        ] {
            if let Some(rest) = s.strip_prefix(prefix) {
                *s = rest;
                return Ok(kind);
            }
        }
        Err(Error::Unsupported)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Signature {
    pub args: [Type; MAX_ARGS],
    pub count: usize,
    pub returns: Type,
}
impl Signature {
    pub fn parse(s: &str) -> Result<Self> {
        let mut rest = s.strip_prefix('(').ok_or(Bad)?;
        let mut args = [Type::Void; MAX_ARGS];
        let mut count = 0;
        while !rest.starts_with(')') {
            let ty = Type::parse(&mut rest)?;
            if ty == Type::Void {
                return Err(Bad);
            }
            *args.get_mut(count).ok_or(Error::Limit)? = ty;
            count += 1;
        }
        rest = &rest[1..];
        let returns = Type::parse(&mut rest)?;
        if !rest.is_empty() {
            return Err(Bad);
        }
        Ok(Self {
            args,
            count,
            returns,
        })
    }
}

pub(super) struct Method<'a> {
    pub signature: Signature,
    pub locals: usize,
    pub stack: usize,
    pub instructions: Vec<Op<'a>>,
    pub tables: Vec<code::BranchTable>,
}
pub(super) struct Program<'a> {
    pub main: usize,
    pub methods: Vec<Method<'a>>,
}

pub(super) struct Body<'a> {
    pub name: &'a str,
    pub descriptor: &'a str,
    pub signature: Signature,
    pub stack: usize,
    pub locals: usize,
    pub bytes: &'a [u8],
}

pub(super) struct Class<'a> {
    pub pool: Pool<'a>,
    pub name: &'a str,
    pub methods: Vec<Body<'a>>,
    pub recipes: Vec<&'a str>,
}

fn recipes<'a>(pool: &Pool<'a>, data: Option<&'a [u8]>) -> Result<Vec<&'a str>> {
    let mut recipes = Vec::new();
    let Some(bytes) = data else {
        return Ok(recipes);
    };
    let mut r = Reader(bytes);
    for _ in 0..r.count(32)? {
        let Constant::Handle(6, member) = pool.item(r.short()?)? else {
            return Err(Error::Unsupported);
        };
        if pool.member(member, 10)?
            != (
                "java/lang/invoke/StringConcatFactory",
                "makeConcatWithConstants",
                "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/invoke/MethodType;Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/invoke/CallSite;",
            )
            || r.short()? != 1
        {
            return Err(Error::Unsupported);
        }
        let Constant::Text(recipe) = pool.item(r.short()?)? else {
            return Err(Bad);
        };
        let recipe = pool.utf(recipe)?;
        if recipe.len() > 1024 || recipe.contains('\u{2}') {
            return Err(Error::Unsupported);
        }
        recipes.push(recipe)
    }
    r.done()?;
    Ok(recipes)
}

pub(super) fn parse<'a>(bytes: &'a [u8], expected: Option<&str>) -> Result<Program<'a>> {
    if bytes.len() > MAX_CLASS {
        return Err(Error::Limit);
    }
    let mut r = Reader(bytes);
    if r.word()? != 0xcafebabe {
        return Err(Bad);
    }
    if r.short()? != 0 || !(52..=65).contains(&r.short()?) {
        return Err(Error::Version);
    }
    let pool = Pool::read(&mut r)?;
    let access = r.short()?;
    let name = pool.class(r.short()?)?;
    let parent = pool.class(r.short()?)?;
    if !super::jar::class_name(name, '/')
        || name.starts_with("java/")
        || name.starts_with("javax/")
        || parent != "java/lang/Object"
        || access & !0x1031 != 0
        || r.short()? != 0
        || r.short()? != 0
    {
        return Err(Error::Unsupported);
    }
    if expected.is_some_and(|n| n != name) {
        return Err(Error::Main);
    }
    let mut main = None;
    let mut constructor = false;
    let mut methods: Vec<Body> = Vec::new();
    let mut total = 0;
    for _ in 0..r.count(64)? {
        let flags = r.short()?;
        let name = pool.utf(r.short()?)?;
        let descriptor = pool.utf(r.short()?)?;
        if flags & !0x109f != 0 || name.is_empty() || name.len() > 128 || descriptor.len() > 256 {
            return Err(Error::Unsupported);
        }
        let signature = Signature::parse(descriptor)?;
        let mut code = Reader(pool.attributes(&mut r, "Code")?.ok_or(Bad)?);
        let stack = code.count(MAX_STACK)?;
        let locals = code.count(MAX_LOCALS)?;
        let bytes = code.block()?;
        if bytes.is_empty() || locals < signature.count {
            return Err(Bad);
        }
        total += bytes.len();
        if total > 16384 {
            return Err(Error::Limit);
        }
        if code.short()? != 0 {
            return Err(Error::Unsupported);
        }
        pool.attributes(&mut code, "Code")?
            .is_none()
            .then_some(())
            .ok_or(Bad)?;
        code.done()?;
        if name == "<init>" {
            // The inert compiler-generated Object constructor is never
            // invoked. An application cannot allocate arbitrary classes.
            let [0x2a, 0xb7, a, b, 0xb1] = bytes else {
                return Err(Error::Unsupported);
            };
            if constructor
                || flags & 8 != 0
                || descriptor != "()V"
                || locals < 1
                || stack < 1
                || pool.member(u16::from_be_bytes([*a, *b]), 10)?
                    != ("java/lang/Object", "<init>", "()V")
            {
                return Err(Error::Unsupported);
            }
            constructor = true;
            continue;
        }
        if flags & 8 == 0 || name.contains(['<', '>', '.', ';', '/', '[']) {
            return Err(Error::Unsupported);
        }
        if methods
            .iter()
            .any(|m| m.name == name && m.descriptor == descriptor)
        {
            return Err(Bad);
        }
        if flags & 7 == 1 && name == "main" && descriptor == "([Ljava/lang/String;)V" {
            main = Some(methods.len())
        }
        methods.push(Body {
            name,
            descriptor,
            signature,
            stack,
            locals,
            bytes,
        });
    }
    let recipes = recipes(&pool, pool.attributes(&mut r, "BootstrapMethods")?)?;
    r.done()?;
    let class = Class {
        pool,
        name,
        methods,
        recipes,
    };
    let mut methods = Vec::with_capacity(class.methods.len());
    for m in &class.methods {
        let (instructions, tables) = code::decode(&class, m)?;
        methods.push(Method {
            signature: m.signature,
            locals: m.locals,
            stack: m.stack,
            instructions,
            tables,
        });
    }
    Ok(Program {
        main: main.ok_or(Error::Main)?,
        methods,
    })
}
