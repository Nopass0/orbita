//! A bounded application process in memory. Each event is transactional.
//! References are small indices into this Activity's own stores.
use crate::{
    Error, Result,
    dex::{Call, Field, MAX_REGISTERS, Node, Op, Program},
};
use Error::State as Bad;
use alloc::{
    string::{String, ToString},
    vec,
    vec::Vec,
};

const STEPS: usize = 4096;
const FRAMES: usize = 12;
const NODES: usize = crate::resources::MAX_NODES;

/// A concrete Android widget represented by a native Orbita control.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Widget {
    /// An Android TextView.
    Text,
    /// An Android Button.
    Button,
}

/// Bounded projection of a visible Android view. A view has no access to
/// Orbita actions or the sign-in, package, notification or system controls.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// Native presentation primitive.
    pub kind: Widget,
    /// Application text, rendered as plain text only.
    pub text: String,
    /// Whether an Android listener can receive a click.
    pub interactive: bool,
    /// Explicit Android text size in scaled pixels when provided.
    pub text_sp: Option<f32>,
    /// Requested horizontal alignment.
    pub centered: bool,
    /// Android left, top, right and bottom padding, in logical pixels.
    pub padding: [u16; 4],
    object: usize,
    columns: u8,
}

/// A running, foreground-only Android activity with private heap and fields.
pub struct Activity {
    program: Program,
    state: State,
    views: Vec<View>,
    title: String,
}

impl Activity {
    pub(crate) fn new(program: Program) -> Result<Self> {
        let mut state = State {
            fields: vec![Value::Int(0); program.fields.len()],
            objects: Vec::new(),
            content: None,
            title: None,
            initialized: false,
            created: false,
        };
        state.event(&program, program.init, &[Value::This])?;
        state.event(&program, program.create, &[Value::This, Value::Int(0)])?;
        let (views, title) = state.visible(&program)?;
        Ok(Self {
            program,
            state,
            views,
            title,
        })
    }

    /// Visible widgets in layout order.
    pub fn views(&self) -> &[View] {
        &self.views
    }

    /// Views in visual rows. Horizontal LinearLayout children have
    /// equal weight and carry the same stable indices as in views().
    pub fn rows(&self) -> impl Iterator<Item = &[View]> {
        let mut rest = self.views.as_slice();
        core::iter::from_fn(move || {
            let count = usize::from(rest.first()?.columns);
            let (row, next) = rest.split_at(count);
            rest = next;
            Some(row)
        })
    }

    /// Insets declared by a root LinearLayout. Standalone views provide
    /// their own insets directly through View::padding.
    pub fn insets(&self) -> [u16; 4] {
        self.state
            .content
            .and_then(|i| self.state.objects.get(i))
            .filter(|o| o.kind.container())
            .map_or([0; 4], |o| o.padding)
    }

    /// Optional title set by Activity.setTitle.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Call onClick with the actual clicked View. A failed callback leaves
    /// the previous fields, content and projected views untouched.
    pub fn click(&mut self, index: usize) -> Result<()> {
        let view = self.views.get(index).filter(|v| v.interactive).ok_or(Bad)?;
        let mut state = self.state.clone();
        let handler = self.program.click.ok_or(Bad)?;
        state.event(
            &self.program,
            handler,
            &[Value::This, Value::Object(view.object)],
        )?;
        let (views, title) = state.visible(&self.program)?;
        self.state = state;
        self.views = views;
        self.title = title;
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    This,
    Int(i32),
    Object(usize),
    String(u16),
    Number(i32),
    Resource(u16),
}
impl Value {
    fn int(self) -> Result<i32> {
        if let Self::Int(n) = self {
            Ok(n)
        } else {
            Err(Bad)
        }
    }
    fn object(self) -> Result<usize> {
        if let Self::Object(i) = self {
            Ok(i)
        } else {
            Err(Bad)
        }
    }
    fn text(self, p: &Program) -> Result<String> {
        match self {
            Self::String(i) => Ok(p.strings.get(usize::from(i)).ok_or(Bad)?.clone()),
            Self::Resource(i) => Ok(String::from(p.resources.text(i)?)),
            Self::Number(i) => Ok(i.to_string()),
            Self::Int(0) => Ok(String::new()),
            _ => Err(Bad),
        }
    }
    fn matches(self, kind: Field) -> bool {
        matches!(
            (self, kind),
            (Self::Int(0), _)
                | (Self::Int(_), Field::Int)
                | (Self::Object(_), Field::View)
                | (
                    Self::Number(_) | Self::String(_) | Self::Resource(_),
                    Field::String
                )
        )
    }
}

#[derive(Clone)]
struct Object {
    kind: Node,
    id: i32,
    ready: bool,
    text: Value,
    children: Vec<usize>,
    listener: bool,
    enabled: bool,
    padding: [u16; 4],
    centered: bool,
    size: Option<f32>,
}
impl Object {
    fn new(kind: Node) -> Self {
        Self {
            kind,
            id: -1,
            ready: false,
            text: Value::Int(0),
            children: Vec::new(),
            listener: false,
            enabled: true,
            padding: [0; 4],
            centered: kind == Node::Button,
            size: None,
        }
    }
}

#[derive(Clone)]
struct State {
    fields: Vec<Value>,
    objects: Vec<Object>,
    content: Option<usize>,
    title: Option<Value>,
    initialized: bool,
    created: bool,
}

struct Frame {
    method: usize,
    ip: usize,
    regs: [Option<Value>; MAX_REGISTERS],
    result: Option<Value>,
}
impl Frame {
    fn new(p: &Program, method: usize, args: &[Value]) -> Result<Self> {
        let m = p.methods.get(method).and_then(Option::as_ref).ok_or(Bad)?;
        if args.len() != usize::from(m.params) {
            return Err(Bad);
        }
        let mut regs = [None; MAX_REGISTERS];
        let first = usize::from(m.registers - m.params);
        for (r, &v) in regs[first..].iter_mut().zip(args) {
            *r = Some(v)
        }
        Ok(Self {
            method,
            ip: 0,
            regs,
            result: None,
        })
    }
    fn get(&self, r: u8) -> Result<Value> {
        self.regs[usize::from(r)].ok_or(Bad)
    }
    fn put(&mut self, r: u8, v: Value) {
        self.regs[usize::from(r)] = Some(v);
    }
}

impl State {
    fn object(&self, i: usize) -> Result<&Object> {
        self.objects.get(i).filter(|v| v.ready).ok_or(Bad)
    }

    fn visible(&self, p: &Program) -> Result<(Vec<View>, String)> {
        if !self.initialized || !self.created {
            return Err(Bad);
        }
        let root = self.content.ok_or(Bad)?;
        let container = self.object(root)?;
        let order = if container.kind == Node::Column {
            container.children.as_slice()
        } else {
            core::slice::from_ref(&root)
        };
        if order.is_empty() {
            return Err(Bad);
        }
        let mut views = Vec::with_capacity(order.len());
        for &index in order {
            let row = self.object(index)?;
            let children = if row.kind == Node::Row {
                row.children.as_slice()
            } else {
                core::slice::from_ref(&index)
            };
            if children.is_empty() {
                return Err(Bad);
            }
            for &object in children {
                let o = self.object(object)?;
                let kind = match o.kind {
                    Node::Text => Widget::Text,
                    Node::Button => Widget::Button,
                    _ => return Err(Bad),
                };
                views.push(View {
                    kind,
                    text: o.text.text(p)?,
                    interactive: o.enabled && o.listener && p.click.is_some(),
                    text_sp: o.size,
                    centered: o.centered,
                    padding: o.padding,
                    object,
                    columns: children.len() as u8,
                });
            }
        }
        let title = self.title.unwrap_or(Value::Int(0)).text(p)?;
        Ok((views, title))
    }

    fn inflate(&mut self, p: &Program, id: u32) -> Result<()> {
        let layout = p.resources.layout(id)?;
        let start = self.objects.len();
        if layout.len() > NODES - start {
            return Err(Error::Budget);
        }
        for item in layout {
            let mut o = Object::new(item.kind);
            o.id = item.id;
            o.ready = true;
            o.enabled = item.enabled;
            o.text = item.text.map_or(Value::Int(0), Value::Resource);
            o.size = item.size;
            o.centered = item.centered;
            o.padding = item.padding;
            let next = self.objects.len();
            if let Some(parent) = item.parent {
                self.objects
                    .get_mut(start + parent)
                    .ok_or(Bad)?
                    .children
                    .push(next);
            }
            self.objects.push(o);
        }
        self.content = Some(start);
        Ok(())
    }

    fn find(&self, id: i32) -> Result<Value> {
        if id < 0 {
            return Ok(Value::Int(0));
        }
        let Some(root) = self.content else {
            return Ok(Value::Int(0));
        };
        let mut pending = vec![root];
        for _ in 0..NODES {
            let Some(index) = pending.pop() else {
                break;
            };
            let o = self.object(index)?;
            if o.id == id {
                return Ok(Value::Object(index));
            }
            pending.extend(o.children.iter().rev().copied());
        }
        Ok(Value::Int(0))
    }

    fn framework(&mut self, p: &Program, call: Call, args: &[Value]) -> Result<Option<Value>> {
        use Call::*;
        let arg = |i: usize| args.get(i).copied().ok_or(Bad);
        let this = arg(0)?;
        match call {
            BaseInit if this == Value::This && !self.initialized => self.initialized = true,
            BaseCreate
                if this == Value::This
                    && self.initialized
                    && !self.created
                    && arg(1)? == Value::Int(0) =>
            {
                self.created = true;
            }
            Inflate if this == Value::This => self.inflate(p, arg(1)?.int()? as u32)?,
            FindView if this == Value::This => return Ok(Some(self.find(arg(1)?.int()?)?)),
            TitleResource | GetString if this == Value::This => {
                let text = Value::Resource(p.resources.reference(arg(1)?.int()? as u32)?);
                if call == GetString {
                    return Ok(Some(text));
                }
                self.title = Some(text);
            }
            SetContent if this == Value::This => {
                let object = arg(1)?.object()?;
                self.object(object)?;
                self.content = Some(object);
            }
            SetTitle if this == Value::This && arg(1)?.matches(Field::String) => {
                self.title = Some(arg(1)?)
            }
            Construct(kind) if arg(1)? == Value::This => {
                let o = self.objects.get_mut(this.object()?).ok_or(Bad)?;
                if o.kind != kind || o.ready {
                    return Err(Bad);
                }
                o.ready = true;
            }
            ToString => return Ok(Some(Value::Number(this.int()?))),
            _ => {
                let receiver = this.object()?;
                let kind = self.object(receiver)?.kind;
                if call == AddView {
                    let child = arg(1)?.object()?;
                    if kind != Node::Column
                        || self.object(child)?.kind.container()
                        || self.objects.iter().any(|o| o.children.contains(&child))
                    {
                        return Err(Bad);
                    }
                    self.objects[receiver].children.push(child);
                    return Ok(None);
                }
                let o = &mut self.objects[receiver];
                match call {
                    GetId => return Ok(Some(Value::Int(o.id))),
                    TextResource if !kind.container() => {
                        o.text = Value::Resource(p.resources.reference(arg(1)?.int()? as u32)?);
                    }
                    SetOrientation if kind == Node::Column && arg(1)?.int()? == 1 => {}
                    SetListener
                        if !kind.container() && arg(1)? == Value::This && p.click.is_some() =>
                    {
                        o.listener = true
                    }
                    SetText if !kind.container() && arg(1)?.matches(Field::String) => {
                        o.text = arg(1)?
                    }
                    SetEnabled if !kind.container() => o.enabled = arg(1)?.int()? != 0,
                    SetPadding => {
                        for i in 0..4 {
                            o.padding[i] = arg(i + 1)?.int()?.clamp(0, 40) as u16
                        }
                    }
                    SetGravity if !kind.container() => o.centered = arg(1)?.int()? & 7 == 1,
                    SetSize if !kind.container() => {
                        let size = f32::from_bits(arg(1)?.int()? as u32);
                        if !size.is_finite() {
                            return Err(Bad);
                        }
                        o.size = Some(size.clamp(10., 42.));
                    }
                    _ => return Err(Bad),
                }
            }
        }
        Ok(None)
    }

    fn event(&mut self, p: &Program, method: usize, args: &[Value]) -> Result<()> {
        let mut stack = vec![Frame::new(p, method, args)?];
        for _ in 0..STEPS {
            let frame = stack.last_mut().ok_or(Bad)?;
            let method = p.methods[frame.method].as_ref().ok_or(Bad)?;
            let op = *method.ops.get(frame.ip).ok_or(Bad)?;
            frame.ip += 1;
            let previous = frame.result.take();
            match op {
                Op::Nop => {}
                Op::Move(a, b) => frame.put(a, frame.get(b)?),
                Op::Result(a) => frame.put(a, previous.ok_or(Bad)?),
                Op::Const(a, n) => frame.put(a, Value::Int(n)),
                Op::Label(a, s) => frame.put(a, Value::String(s)),
                Op::Neg(a, b) => frame.put(a, Value::Int(frame.get(b)?.int()?.wrapping_neg())),
                Op::Cast(r, ty) => {
                    let value = frame.get(r)?;
                    if value != Value::Int(0) {
                        let kind = self.object(value.object()?)?.kind;
                        if !match ty {
                            None => true,
                            Some(Node::Text) => matches!(kind, Node::Text | Node::Button),
                            Some(Node::Column) => kind.container(),
                            Some(other) => other == kind,
                        } {
                            return Err(Bad);
                        }
                    }
                }
                Op::New(a, kind) => {
                    if self.objects.len() >= NODES {
                        return Err(Error::Budget);
                    }
                    frame.put(a, Value::Object(self.objects.len()));
                    self.objects.push(Object::new(kind));
                }
                Op::Field {
                    store,
                    register,
                    actor,
                    field,
                } => {
                    if frame.get(actor)? != Value::This {
                        return Err(Bad);
                    }
                    let index = usize::from(field);
                    if store {
                        let value = frame.get(register)?;
                        if !value.matches(p.fields[index]) {
                            return Err(Bad);
                        }
                        self.fields[index] = value;
                    } else {
                        frame.put(register, self.fields[index])
                    }
                }
                Op::Goto(to) => frame.ip = usize::from(to),
                Op::If {
                    condition,
                    left,
                    right,
                    target,
                } => {
                    let x = frame.get(left)?;
                    let y = right
                        .map(|r| frame.get(r))
                        .transpose()?
                        .unwrap_or(Value::Int(0));
                    let jump = match condition {
                        0 => x == y,
                        1 => x != y,
                        2 => x.int()? < y.int()?,
                        3 => x.int()? >= y.int()?,
                        4 => x.int()? > y.int()?,
                        5 => x.int()? <= y.int()?,
                        _ => return Err(Bad),
                    };
                    if jump {
                        frame.ip = usize::from(target)
                    }
                }
                Op::Math {
                    operation,
                    dst,
                    left,
                    right,
                } => {
                    let value =
                        arithmetic(operation, frame.get(left)?.int()?, frame.get(right)?.int()?)?;
                    frame.put(dst, Value::Int(value));
                }
                Op::Literal {
                    operation,
                    dst,
                    left,
                    right,
                } => {
                    let x = frame.get(left)?.int()?;
                    // rsub-int literals reverse their operands.
                    let value = if operation == 1 {
                        right.wrapping_sub(x)
                    } else {
                        arithmetic(operation, x, right)?
                    };
                    frame.put(dst, Value::Int(value));
                }
                Op::Invoke { target, argc, args } => {
                    let mut values = [Value::Int(0); 5];
                    let params = &mut values[..usize::from(argc)];
                    for (slot, r) in params.iter_mut().zip(args) {
                        *slot = frame.get(r)?
                    }
                    if let Call::Local(method) = target {
                        if stack.len() >= FRAMES {
                            return Err(Error::Budget);
                        }
                        stack.push(Frame::new(p, method, params)?);
                    } else {
                        frame.result = self.framework(p, target, params)?;
                    }
                }
                Op::Return(r) => {
                    let value = r.map(|r| frame.get(r)).transpose()?;
                    stack.pop();
                    if let Some(caller) = stack.last_mut() {
                        caller.result = value
                    } else {
                        return Ok(());
                    }
                }
            }
        }
        Err(Error::Budget)
    }
}

fn arithmetic(op: u8, x: i32, y: i32) -> Result<i32> {
    Ok(match op {
        0 => x.wrapping_add(y),
        1 => x.wrapping_sub(y),
        2 => x.wrapping_mul(y),
        3 if y != 0 => x.wrapping_div(y),
        4 if y != 0 => x.wrapping_rem(y),
        5 => x & y,
        6 => x | y,
        7 => x ^ y,
        8 => x.wrapping_shl(y as u32),
        9 => x.wrapping_shr(y as u32),
        10 => (x as u32).wrapping_shr(y as u32) as i32,
        _ => return Err(Bad),
    })
}
