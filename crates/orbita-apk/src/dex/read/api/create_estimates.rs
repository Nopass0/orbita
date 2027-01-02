//! Resolve Rule.estimateLength on actual linked rule classes. Numeric
//! rules also implement Rule through NumberRule. Constructor binding
//! has verified these interface chains and the exact instance fields.
use super::*;

#[derive(Clone)]
pub(crate) struct Estimate {
    pub kind: u16,
    pub method: Body,
    pub text: Option<u16>,
}
impl Estimate {
    pub(crate) fn key(&self, file: u16) -> usize {
        self.method.key(file)
    }
}
fn bind(
    s: &mut Symbols<'_, '_>,
    pattern: &Pattern,
    kind: u16,
    text: Option<u16>,
) -> Result<Estimate> {
    let (_, class) = lookup(s, usize::from(pattern.file), kind)?;
    let method = class.method("estimateLength", "()I").ok_or(Bad)?;
    if method.direct || method.access != 1 || method.code_offset.is_none() {
        return Err(Bad);
    }
    let shape = if text.is_some() {
        (2, 1, 1, 7)
    } else {
        (2, 1, 0, 2)
    };
    let mut c = Decoder::plain(s, &class, method, shape)?;
    if let Some(field) = text {
        c.fixed(
            0x1054,
            Op::Startup(StartupOp::ReadMember {
                dst: 0,
                receiver: 1,
                field,
            }),
        )?;
        c.require(field)?;
        if c.invoke(0x6e, &[0], STRING, "length", "()I")? != pattern.length {
            return Err(Bad);
        }
        c.fixed(0x000a, Op::Result(0))?;
    } else {
        // const/4 v0, #+B. Preserve the signed operand in the native image.
        let word = c.word()?;
        let width = (word as i16) >> 12;
        if word & 0x0fff != 0x0012 || width <= 0 {
            return Err(Bad);
        }
        c.emit(Op::Const(0, i32::from(width)));
    }
    c.fixed(0x000f, Op::Return(Some(0)))?;
    Ok(Estimate {
        kind,
        method: c.finish(method)?,
        text,
    })
}
pub(super) fn link(s: &mut Symbols<'_, '_>, pattern: &Pattern) -> Result<[Estimate; 7]> {
    let [padded, two, plain] = &pattern.numbers.as_ref().ok_or(Bad)?.classes;
    let [character, string] = pattern.text_rules.as_deref().ok_or(Bad)?;
    let [month, short] = pattern.month_rules.as_deref().ok_or(Bad)?;
    Ok([
        bind(s, pattern, padded.kind, None)?,
        bind(s, pattern, two.kind, None)?,
        bind(s, pattern, plain.kind, None)?,
        bind(s, pattern, character.kind, None)?,
        bind(s, pattern, string.kind, Some(string.field))?,
        bind(s, pattern, month.kind, None)?,
        bind(s, pattern, short.kind, None)?,
    ])
}
