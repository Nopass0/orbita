//! One drawable, mounted in this screen's widget tree. User code never runs
//! on the compositor's stack. Invalidation only marks the canvas as dirty,
//! and successful event dispatch submits at most one replacement frame.
use super::*;
use crate::dex::ViewCall;

mod motion;
pub use motion::TouchAction;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub(super) struct Instance {
    object: usize,
    dirty: bool,
    posted: bool,
    pointer: Option<[u32; 2]>,
    size: [i32; 2],
    measured: Option<Viewport>,
    fill_height: Option<bool>,
}

impl Instance {
    pub(super) fn object(self) -> usize {
        self.object
    }
}

impl State {
    pub(super) fn custom_is(&self, id: usize) -> bool {
        self.custom_view.is_some_and(|v| v.object == id)
    }

    pub(super) fn new_custom(&mut self, p: &Program) -> Result<Value> {
        if self.custom_view.is_some() || p.custom_view.is_none() {
            return Err(Error::Framework);
        }
        let object = self.objects.len();
        if object >= NODES {
            return Err(Error::Budget);
        }
        self.objects.push(Object::new(Node::Image));
        self.custom_view = Some(Instance {
            object,
            dirty: true,
            posted: false,
            pointer: None,
            size: [0, 0],
            measured: None,
            fill_height: None,
        });
        Ok(Value::Object(object))
    }

    pub(super) fn check_custom(&self, value: Value) -> Result<()> {
        if value == Value::Int(0) {
            return Ok(());
        }
        let id = value.object()?;
        if !self.custom_is(id) || self.object(id)?.kind != Node::Image {
            return Err(Bad);
        }
        Ok(())
    }

    pub(super) fn view_call(
        &mut self,
        p: &Program,
        frame: &mut Frame,
        op: ViewCall,
        args: &[Value],
    ) -> Result<Option<Frame>> {
        use ViewCall::*;
        let plan = p.custom_view.as_ref().ok_or(Bad)?;
        if let Motion(member) = op {
            if plan.touch != Some(frame.method) {
                return Err(Bad);
            }
            frame.result = Some(motion::read(member, args)?);
            return Ok(None);
        }
        let view = self.custom_view.as_mut().ok_or(Bad)?;
        let Some((Value::Object(id), rest)) = args.split_first() else {
            return Err(Bad);
        };
        if view.object != *id {
            return Err(Bad);
        }
        let object = self.objects.get_mut(*id).ok_or(Bad)?;
        match (op, rest) {
            (Init(entry), [Value::This | Value::Application])
                if entry == plan.init && !object.ready =>
            {
                return Ok(Some(Frame::new(p, entry, args)?));
            }
            (ParentInit, [Value::This | Value::Application])
                if frame.method == plan.init && !object.ready =>
            {
                object.ready = true;
            }
            _ if !object.ready => return Err(Bad),
            (ParentDraw, [Value::Graphic(crate::dex::Graphic::Canvas, slot)])
                if frame.method == plan.draw =>
            {
                self.graphics.ready(crate::dex::Graphic::Canvas, *slot)?;
            }
            (ParentSize, [Value::Int(w), Value::Int(h), Value::Int(_), Value::Int(_)])
                if plan.size == Some(frame.method) && view.size == [*w, *h] => {}
            (ParentTouch, [Value::Motion(..)]) if plan.touch == Some(frame.method) => {
                // A plain View with no platform click listener does not consume it.
                frame.result = Some(Value::Int(0));
            }
            (Post, []) => view.posted = true,
            (Edit(method), [] | [Value::Int(_)]) if plan.edits.contains(&method) => {
                return Ok(Some(Frame::new(p, method, args)?));
            }
            (Width | Height, []) => {
                frame.result = Some(Value::Int(view.size[usize::from(op == Height)]));
            }
            (Invalidate, []) => view.dirty = true,
            (Background, [Value::Int(argb)]) => {
                object.background = Some(*argb as u32);
                view.dirty = true;
            }
            _ => return Err(Bad),
        }
        Ok(None)
    }

    // Find the actual mounted parent chain. Merely constructing a view or
    // detaching it must not invoke user code. visible() separately validates
    // the entire graph before the event can be committed.
    fn view_size(&self, p: &Program, view: Instance) -> Result<Option<([i32; 2], u16)>> {
        let root = self.display_root()?;
        let id = view.object;
        let mut child = id;
        let mut inset = 0;
        for _ in 0..=8 {
            let o = self.object(child)?;
            inset += i32::from(o.padding[0]) + i32::from(o.padding[2]);
            if child == root {
                let vp = p
                    .viewport
                    .unwrap_or(Viewport::from_window(320., 480., 1., false).ok_or(Bad)?);
                let height = if view.fill_height.unwrap_or(root == id) {
                    vp.drawing_height()
                } else {
                    self.objects[id].image_height
                };
                return Ok(Some((vp.drawing_size(inset, height)?, height)));
            }
            let Some(parent) = self
                .objects
                .iter()
                .position(|o| o.children.contains(&child))
            else {
                return Ok(None);
            };
            child = parent;
        }
        Err(Bad)
    }

    pub(super) fn view_layout(&mut self, id: usize, fill: bool) {
        if let Some(view) = &mut self.custom_view
            && view.object == id
        {
            view.fill_height = Some(fill);
        }
    }

    pub(super) fn flush_view(&mut self, p: &Program, b: &mut Budget) -> Result<()> {
        let Some(instance) = self.custom_view else {
            return Ok(());
        };
        if !self.created || self.content.is_none() {
            return Ok(());
        }
        let Some((size, height)) = self.view_size(p, instance)? else {
            return Ok(());
        };
        let view = self.custom_view.as_mut().ok_or(Bad)?;
        view.measured = p.viewport;
        let object = &mut self.objects[instance.object];
        object.image_height = height;
        if !instance.dirty && size == instance.size {
            return Ok(());
        }
        let plan = p.custom_view.as_ref().ok_or(Bad)?;
        view.size = size;
        if size != instance.size {
            // Geometry changes close the old input sequence before a new
            // coordinate system becomes visible. The first old extent is 0.
            view.pointer = None;
            if let Some(method) = plan.size {
                let args = [
                    Value::Object(instance.object),
                    Value::Int(size[0]),
                    Value::Int(size[1]),
                    Value::Int(instance.size[0]),
                    Value::Int(instance.size[1]),
                ];
                let frame = Frame::new(p, method, &args)?;
                if self.run_stack(p, frame, b, false)?.is_some() {
                    return Err(Bad);
                }
            }
        }
        let view = self.custom_view.as_mut().ok_or(Bad)?;
        view.dirty = false;
        view.posted = false;
        let object = &mut self.objects[instance.object];
        let (slot, canvas) = self.graphics.view_canvas(
            size,
            object.background.unwrap_or(0),
            object.drawing,
            &mut b.graphics,
        )?;
        object.drawing = Some(slot);
        let draw = p.custom_view.as_ref().ok_or(Bad)?.draw;
        let frame = Frame::new(p, draw, &[Value::Object(instance.object), canvas])?;
        // Shared event limits apply to this callback, including allocations
        // and CPU work already charged by the Activity invoking invalidate.
        if self.run_stack(p, frame, b, false)?.is_some() {
            return Err(Bad);
        }
        Ok(())
    }
}

impl Activity {
    // A metrics-only Activity can still need a fresh canvas. Polling this
    // flag never runs guest code, allocates graphics, or grants capabilities.
    pub(super) fn drawing_pending(&self) -> bool {
        let Some(view) = self.state.custom_view else {
            return false;
        };
        if view.measured == self.program.viewport
            || !self
                .views
                .iter()
                .any(|v| v.identity() == view.object && v.is_visible())
        {
            return false;
        }
        matches!(self.state.view_size(&self.program, view), Ok(Some((size, height)))
            if size != view.size || self.state.objects[view.object].image_height != height)
    }

    /// True only for a mounted View that supplied its own onDraw output.
    /// The host should present these pixels edge to edge, like a native view.
    pub fn is_custom_view(&self, identity: usize) -> bool {
        self.state.custom_is(identity)
            && self
                .views
                .iter()
                .any(|v| v.identity() == identity && v.is_visible())
            && self.drawing_image(identity).is_some()
    }
}
