//! Iterative operand-stack machine. Java objects are indices into one local
//! heap. A frame never stores a host reference, closure, pointer or file.
use super::{
    Cancellation, Error, MAX_OUTPUT, Output, Result,
    class::{MAX_ARGS, Method, Program, Type},
    code::{Call, Op},
};
use Error::State as Bad;
use alloc::{
    collections::BTreeMap,
    string::{String, ToString},
    vec,
    vec::Vec,
};

const MAX_HEAP: usize = 128 * 1024;
const MAX_OBJECTS: usize = 384;
const MAX_TEXT: usize = 4096;
const MAX_FRAMES: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Value {
    Empty,
    Int(i32),
    Ref(usize),
    Null,
}

impl Value {
    fn int(self) -> Result<i32> {
        if let Self::Int(n) = self {
            Ok(n)
        } else {
            Err(Bad)
        }
    }
    fn reference(self) -> Result<usize> {
        if let Self::Ref(i) = self {
            Ok(i)
        } else {
            Err(Bad)
        }
    }
    fn check(self, int: bool) -> Result<Self> {
        if matches!(
            (self, int),
            (Self::Int(_), true) | (Self::Ref(_) | Self::Null, false)
        ) {
            Ok(self)
        } else {
            Err(Bad)
        }
    }
}

enum Object {
    Out,
    Text(String),
    Builder(Option<String>),
    Ints(Vec<i32>),
    Args(Vec<usize>),
}

struct State {
    heap: Vec<Object>,
    literals: BTreeMap<u16, Value>,
    bytes: usize,
    output: String,
    lines: usize,
    fuel: u32,
}

impl State {
    fn new(fuel: u32) -> Self {
        Self {
            heap: vec![Object::Out],
            literals: BTreeMap::new(),
            bytes: 0,
            output: String::new(),
            lines: 0,
            fuel,
        }
    }
    fn charge(&mut self, n: usize) -> Result<()> {
        self.fuel = self.fuel.checked_sub(n as u32).ok_or(Error::Budget)?;
        Ok(())
    }
    fn reserve(&mut self, n: usize) -> Result<()> {
        if n > MAX_HEAP - self.bytes {
            return Err(Error::Limit);
        }
        self.charge(n / 4)?;
        self.bytes += n;
        Ok(())
    }
    fn allocate(&mut self, object: Object) -> Result<Value> {
        if self.heap.len() >= MAX_OBJECTS {
            return Err(Error::Limit);
        }
        let id = self.heap.len();
        self.heap.push(object);
        Ok(Value::Ref(id))
    }
    fn string(&mut self, text: String) -> Result<Value> {
        if text.len() > MAX_TEXT {
            return Err(Error::Limit);
        }
        self.reserve(text.len())?;
        self.allocate(Object::Text(text))
    }
    fn literal(&mut self, id: u16, text: &str) -> Result<Value> {
        if let Some(v) = self.literals.get(&id) {
            return Ok(*v);
        }
        let v = self.string(String::from(text))?;
        self.literals.insert(id, v);
        Ok(v)
    }
    fn args(&mut self, args: &[String]) -> Result<Value> {
        let mut refs = Vec::with_capacity(args.len());
        for text in args {
            refs.push(self.string(text.clone())?.reference()?)
        }
        self.allocate(Object::Args(refs))
    }
    fn matches(&self, value: Value, ty: Type) -> Result<()> {
        let valid = match value {
            Value::Int(_) => ty == Type::Int,
            Value::Null => matches!(ty, Type::Str | Type::Ints | Type::Args),
            Value::Ref(i) => matches!(
                (self.heap.get(i), ty),
                (Some(Object::Text(_)), Type::Str)
                    | (Some(Object::Ints(_)), Type::Ints)
                    | (Some(Object::Args(_)), Type::Args)
            ),
            _ => false,
        };
        if valid { Ok(()) } else { Err(Bad) }
    }
    fn text(&self, value: Value) -> Result<&str> {
        match self.heap.get(value.reference()?).ok_or(Bad)? {
            Object::Text(text) => Ok(text),
            _ => Err(Bad),
        }
    }
    fn render(&mut self, value: Value, ty: Type) -> Result<String> {
        self.matches(value, ty)?;
        let text = match (ty, value) {
            (Type::Int, Value::Int(i)) => i.to_string(),
            (Type::Str, Value::Null) => String::from("null"),
            (Type::Str, _) => String::from(self.text(value)?),
            _ => return Err(Bad),
        };
        self.charge(text.len() / 4)?;
        Ok(text)
    }
    fn print(&mut self, text: &str, newline: bool) -> Result<()> {
        if text.chars().any(|ch| {
            ch.is_control() && !matches!(ch, '\n' | '\t')
                || matches!(ch,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        }) {
            return Err(Error::Value);
        }
        self.lines += text.bytes().filter(|&b| b == b'\n').count() + usize::from(newline);
        if self.lines > 256 || self.output.len() + text.len() + usize::from(newline) > MAX_OUTPUT {
            return Err(Error::Budget);
        }
        self.output.push_str(text);
        if newline {
            self.output.push('\n')
        }
        Ok(())
    }
    fn builder(&mut self, id: usize) -> Result<&mut Option<String>> {
        let Object::Builder(builder) = self.heap.get_mut(id).ok_or(Bad)? else {
            return Err(Bad);
        };
        Ok(builder)
    }
    fn invoke(&mut self, call: Call, frame: &mut Frame) -> Result<()> {
        use Call::*;
        let result = match call {
            Local(_) => return Err(Bad),
            Print(arg, newline) => {
                let text = match arg {
                    None => String::new(),
                    Some(kind) => self.render(frame.pop()?, kind)?,
                };
                if frame.pop()? != Value::Ref(0) {
                    return Err(Bad);
                }
                return self.print(&text, newline);
            }
            ParseInt => {
                let v = frame.pop()?;
                self.charge(self.text(v)?.len())?;
                Value::Int(self.text(v)?.parse::<i32>().map_err(|_| Error::Value)?)
            }
            IntegerString => self.string(frame.int()?.to_string())?,
            Length => {
                let v = frame.pop()?;
                self.charge(self.text(v)?.len())?;
                Value::Int(self.text(v)?.encode_utf16().count() as i32)
            }
            CharAt => {
                let index = frame.index()?;
                let v = frame.pop()?;
                self.charge(self.text(v)?.len())?;
                Value::Int(i32::from(
                    self.text(v)?
                        .encode_utf16()
                        .nth(index)
                        .ok_or(Error::Value)?,
                ))
            }
            Equals => {
                let obj = frame.pop()?.check(false)?;
                let s = frame.pop()?;
                self.charge(self.text(s)?.len())?;
                Value::Int(i32::from(
                    self.text(obj).is_ok_and(|t| Some(t) == self.text(s).ok()),
                ))
            }
            Abs => Value::Int(frame.int()?.wrapping_abs()),
            Min | Max => {
                let y = frame.int()?;
                let x = frame.int()?;
                Value::Int(if matches!(call, Min) {
                    x.min(y)
                } else {
                    x.max(y)
                })
            }
            InitBuilder => {
                let id = frame.pop()?.reference()?;
                let b = self.builder(id)?;
                if b.is_some() {
                    return Err(Bad);
                }
                *b = Some(String::new());
                return Ok(());
            }
            Append(ty) => {
                let text = self.render(frame.pop()?, ty)?;
                let builder = frame.pop()?;
                self.reserve(text.len())?;
                let b = self.builder(builder.reference()?)?.as_mut().ok_or(Bad)?;
                if b.len() + text.len() > MAX_TEXT {
                    return Err(Error::Limit);
                }
                b.push_str(&text);
                builder
            }
            FinishBuilder => {
                let id = frame.pop()?.reference()?;
                let text = self.builder(id)?.as_ref().ok_or(Bad)?.clone();
                self.string(text)?
            }
            Concat(recipe, sig) => {
                let args = frame.take_args(sig.count)?;
                let mut text = String::new();
                let mut i = 0;
                for ch in recipe.chars() {
                    if ch == '\u{1}' {
                        let v = *args.get(i).ok_or(Bad)?;
                        text.push_str(&self.render(v, sig.args[i])?);
                        i += 1;
                    } else {
                        text.push(ch)
                    }
                    if text.len() > MAX_TEXT {
                        return Err(Error::Limit);
                    }
                }
                self.string(text)?
            }
        };
        frame.push(result)
    }
}

struct Frame {
    method: usize,
    ip: usize,
    limit: usize,
    locals: Vec<Value>,
    stack: Vec<Value>,
}
impl Frame {
    fn new(id: usize, method: &Method, args: &[Value], state: &State) -> Result<Self> {
        if args.len() != method.signature.count || args.len() > method.locals {
            return Err(Bad);
        }
        let mut locals = vec![Value::Empty; method.locals];
        for (i, &v) in args.iter().enumerate() {
            state.matches(v, method.signature.args[i])?;
            locals[i] = v;
        }
        Ok(Self {
            method: id,
            ip: 0,
            limit: method.stack,
            locals,
            stack: Vec::with_capacity(method.stack),
        })
    }
    fn push(&mut self, v: Value) -> Result<()> {
        if self.stack.len() >= self.limit {
            return Err(Bad);
        }
        self.stack.push(v);
        Ok(())
    }
    fn pop(&mut self) -> Result<Value> {
        self.stack.pop().ok_or(Bad)
    }
    fn int(&mut self) -> Result<i32> {
        self.pop()?.int()
    }
    fn index(&mut self) -> Result<usize> {
        usize::try_from(self.int()?).map_err(|_| Error::Value)
    }
    fn take_args(&mut self, n: usize) -> Result<[Value; MAX_ARGS]> {
        let mut args = [Value::Empty; MAX_ARGS];
        for value in args.get_mut(..n).ok_or(Bad)?.iter_mut().rev() {
            *value = self.pop()?
        }
        Ok(args)
    }
    fn branch(&mut self, op: u8) -> Result<bool> {
        let (x, y, cond) = match op {
            0x99..=0x9e => (self.int()?, 0, op - 0x99),
            0x9f..=0xa4 => {
                let y = self.int()?;
                (self.int()?, y, op - 0x9f)
            }
            0xa5 | 0xa6 => {
                let right = self.pop()?.check(false)?;
                let left = self.pop()?.check(false)?;
                return Ok((left == right) == (op == 0xa5));
            }
            0xa7 => return Ok(true),
            0xc6 | 0xc7 => return Ok((self.pop()?.check(false)? == Value::Null) == (op == 0xc6)),
            _ => return Err(Bad),
        };
        Ok(match cond {
            0 => x == y,
            1 => x != y,
            2 => x < y,
            3 => x >= y,
            4 => x > y,
            5 => x <= y,
            _ => return Err(Bad),
        })
    }
}

fn math(op: u8, x: i32, y: i32) -> Result<i32> {
    Ok(match op {
        0x60 => x.wrapping_add(y),
        0x64 => x.wrapping_sub(y),
        0x68 => x.wrapping_mul(y),
        0x6c | 0x70 if y == 0 => return Err(Error::Division),
        0x6c => x.wrapping_div(y),
        0x70 => x.wrapping_rem(y),
        0x78 => x.wrapping_shl(y as u32),
        0x7a => x.wrapping_shr(y as u32),
        0x7c => (x as u32).wrapping_shr(y as u32) as i32,
        0x7e => x & y,
        0x80 => x | y,
        0x82 => x ^ y,
        _ => return Err(Bad),
    })
}

pub(super) fn run(
    program: &Program,
    args: &[String],
    signal: &Cancellation,
    fuel: u32,
) -> Result<Output> {
    use Op::*;
    let mut state = State::new(fuel);
    let arguments = state.args(args)?;
    let main = program.methods.get(program.main).ok_or(Bad)?;
    let mut frames = vec![Frame::new(program.main, main, &[arguments], &state)?];
    let mut instructions = 0;
    loop {
        if instructions & 127 == 0 {
            signal.check()?
        }
        state.charge(1)?;
        instructions += 1;
        let frame = frames.last_mut().ok_or(Bad)?;
        let method = program.methods.get(frame.method).ok_or(Bad)?;
        let op = *method.instructions.get(frame.ip).ok_or(Bad)?;
        frame.ip += 1;
        match op {
            Nop => {}
            Int(i) => frame.push(Value::Int(i))?,
            Null => frame.push(Value::Null)?,
            Text(id, text) => frame.push(state.literal(id, text)?)?,
            Load(i, int) => frame.push(frame.locals.get(i).copied().ok_or(Bad)?.check(int)?)?,
            Store(i, int) => {
                let value = frame.pop()?.check(int)?;
                *frame.locals.get_mut(i).ok_or(Bad)? = value;
            }
            Increment(i, n) => {
                let slot = frame.locals.get_mut(i).ok_or(Bad)?;
                *slot = Value::Int(slot.int()?.wrapping_add(n));
            }
            NewInts => {
                let count = frame.index()?;
                if count > 8192 {
                    return Err(Error::Limit);
                }
                state.reserve(count * 4)?;
                frame.push(state.allocate(Object::Ints(vec![0; count]))?)?
            }
            ArrayLength => {
                let id = frame.pop()?.reference()?;
                let length = match state.heap.get(id).ok_or(Bad)? {
                    Object::Ints(v) => v.len(),
                    Object::Args(v) => v.len(),
                    _ => return Err(Bad),
                };
                frame.push(Value::Int(length as i32))?
            }
            Element(int) => {
                let i = frame.index()?;
                let id = frame.pop()?.reference()?;
                let v = match state.heap.get(id).ok_or(Bad)? {
                    Object::Ints(v) if int => Value::Int(*v.get(i).ok_or(Error::Value)?),
                    Object::Args(v) if !int => Value::Ref(*v.get(i).ok_or(Error::Value)?),
                    _ => return Err(Bad),
                };
                frame.push(v)?
            }
            PutInt => {
                let v = frame.int()?;
                let i = frame.index()?;
                let id = frame.pop()?.reference()?;
                let Object::Ints(data) = state.heap.get_mut(id).ok_or(Bad)? else {
                    return Err(Bad);
                };
                *data.get_mut(i).ok_or(Error::Value)? = v;
            }
            Pop => {
                frame.pop()?;
            }
            Dup => frame.push(*frame.stack.last().ok_or(Bad)?)?,
            Dup2 => {
                let second = frame.pop()?;
                let first = frame.pop()?;
                for v in [first, second, first, second] {
                    frame.push(v)?
                }
            }
            Swap => {
                let second = frame.pop()?;
                let first = frame.pop()?;
                frame.push(second)?;
                frame.push(first)?;
            }
            Math(op) => {
                let y = frame.int()?;
                let x = frame.int()?;
                frame.push(Value::Int(math(op, x, y)?))?
            }
            Negate => {
                let v = frame.int()?;
                frame.push(Value::Int(v.wrapping_neg()))?
            }
            Narrow(op) => {
                let x = frame.int()?;
                let n = match op {
                    0x91 => i32::from(x as i8),
                    0x92 => i32::from(x as u16),
                    0x93 => i32::from(x as i16),
                    _ => return Err(Bad),
                };
                frame.push(Value::Int(n))?
            }
            Jump(op, target) => {
                if frame.branch(op)? {
                    frame.ip = target
                }
            }
            Switch(id) => frame.ip = method.tables.get(id).ok_or(Bad)?.target(frame.int()?),
            Stream => frame.push(Value::Ref(0))?,
            Builder => frame.push(state.allocate(Object::Builder(None))?)?,
            Invoke(Call::Local(id)) => {
                let callee = program.methods.get(id).ok_or(Bad)?;
                let n = callee.signature.count;
                let args = frame.take_args(n)?;
                if frames.len() >= MAX_FRAMES {
                    return Err(Error::Budget);
                }
                frames.push(Frame::new(id, callee, &args[..n], &state)?);
            }
            Invoke(call) => state.invoke(call, frame)?,
            Return(op) => {
                let result = if op == 0xb1 {
                    None
                } else {
                    let value = frame.pop()?;
                    state.matches(value, method.signature.returns)?;
                    Some(value)
                };
                if !frame.stack.is_empty() {
                    return Err(Bad);
                }
                frames.pop();
                if let Some(previous) = frames.last_mut() {
                    if let Some(v) = result {
                        previous.push(v)?
                    }
                } else {
                    signal.check()?;
                    return Ok(Output {
                        text: state.output,
                        instructions,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn java_integer_semantics_and_untrusted_output_bounds() {
        assert_eq!(math(0x60, i32::MAX, 1), Ok(i32::MIN));
        assert_eq!(math(0x6c, i32::MIN, -1), Ok(i32::MIN));
        assert_eq!(math(0x70, 1, 0), Err(Error::Division));
        assert_eq!(math(0x7c, -1, 33), Ok(i32::MAX));
        let mut state = State::new(10000);
        assert_eq!(state.print("\x1b[2J", false), Err(Error::Value));
        assert_eq!(state.print("\u{202e}", true), Err(Error::Value));
        assert_eq!(
            state.print(&"A".repeat(MAX_OUTPUT), true),
            Err(Error::Budget)
        );
    }
}
