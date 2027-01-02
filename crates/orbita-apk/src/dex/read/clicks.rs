//! D8 emits either a direct forwarding method or a static synthetic bridge
//! into a private Activity method. Bind only a lossless (Activity, View)
//! projection. All methods, including the wrappers, are verified normally.
use super::*;

pub(super) fn link(
    unit: &Tables<'_>,
    base: usize,
    bodies: &BTreeMap<usize, Body>,
    compiled: &[Option<Method>],
    handlers: &BTreeMap<usize, listeners::Definition>,
    output: &mut BTreeMap<usize, Listener>,
) {
    for (&class, def) in handlers {
        if def.relocated || def.kind != ListenerKind::Activity || def.fields != 1 {
            continue;
        }
        let Some(init) = def.init else { continue };
        let Some(binding) = output.get_mut(&init) else {
            continue;
        };
        let code = ClickCode {
            unit,
            base,
            bodies,
            compiled,
        };
        binding.direct = code.target(class, def.owner, init, binding);
    }
}

struct ClickCode<'a> {
    unit: &'a Tables<'a>,
    base: usize,
    bodies: &'a BTreeMap<usize, Body>,
    compiled: &'a [Option<Method>],
}

impl ClickCode<'_> {
    // Always rebase within this DEX. A neighboring DEX can reuse every
    // local class index, field index and method index.
    fn signature(&self, id: usize, owner: usize, access: usize) -> Option<&str> {
        let local = id.checked_sub(self.base)?;
        let declaration = self.unit.methods.get(local)?;
        let body = self.bodies.get(&local)?;
        if declaration.class != owner || body.access != access || body.bootstrap.is_some() {
            return None;
        }
        Some(
            self.unit
                .protos
                .get(declaration.signature)?
                .descriptor
                .as_str(),
        )
    }

    fn method(&self, id: usize) -> Option<&Method> {
        let method = self.compiled.get(id.checked_sub(self.base)?)?.as_ref()?;
        (method.params == 2 && method.pairs == 0).then_some(method)
    }

    fn invoke(&self, id: usize, offset: usize) -> Option<u8> {
        // The decoded Invoke identifies the callee. Retain the distinction
        // between virtual, direct and static at the original call site.
        let p = self.bodies.get(&id.checked_sub(self.base)?)?.code;
        if self.unit.d.word(p + 12).ok()? != offset + 4 {
            return None;
        }
        Some(self.unit.d.u16(p + 16 + offset * 2).ok()? as u8)
    }

    fn target(&self, class: usize, owner: usize, init: usize, binding: &Listener) -> Option<usize> {
        let &[(field, 1)] = binding.captures.as_slice() else {
            return None;
        };
        let host = self.unit.class(owner).ok()?;
        if binding.kind != ListenerKind::Activity
            || binding.class_init.is_some()
            || self
                .signature(init, class, 0x11001)?
                .strip_prefix('(')?
                .strip_suffix(")V")?
                != host
            || self.signature(binding.click, class, 0x11)? != ONE_VIEW
        {
            return None;
        }
        let callback = self.method(binding.click)?;
        let first = forward(callback, Some((field, init)))?;
        let (body, access) = match self.invoke(binding.click, 2)? {
            0x6e | 0x74 => (first, 0x1000),
            0x71 | 0x77 => {
                let proto = self.signature(first, owner, 0x1009)?;
                if proto.strip_prefix('(')?.strip_prefix(host)? != &ONE_VIEW[1..]
                    || !matches!(self.invoke(first, 0)?, 0x70 | 0x76)
                {
                    return None;
                }
                (forward(self.method(first)?, None)?, 0x1002)
            }
            _ => return None,
        };
        self.method(body)?;
        (self.signature(body, owner, access)? == ONE_VIEW).then_some(body)
    }
}

// An extra effect, catch handler, reordered argument or different receiver
// keeps the ordinary invocation path. A class name never enables this path.
fn forward(method: &Method, capture: Option<(u16, usize)>) -> Option<usize> {
    if method.guard.is_some() || method.params != 2 || method.pairs != 0 {
        return None;
    }
    let receiver = method.registers.checked_sub(2)?;
    let view = receiver + 1;
    let (owner, tail) = match (capture, method.ops.as_slice()) {
        (
            Some(expected),
            [
                Op::ReadListener {
                    dst,
                    actor,
                    field,
                    init,
                },
                tail @ ..,
            ],
        ) if *actor == receiver && *dst != view && (*field, *init) == expected => (*dst, tail),
        (None, ops) => (receiver, ops),
        _ => return None,
    };
    match tail {
        [
            Op::Invoke {
                target: Call::Local(id),
                argc: 2,
                args,
            },
            Op::Return(None),
        ] if args[..2] == [owner, view] => Some(*id),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
