//! Account for each confirmed return and keep unresolved calls visible.
//! A completed attachInfo is not a publication or a grant.
use super::*;

impl State {
    pub(in crate::activity::prologue) fn initialized(&self) -> bool {
        self.attached.is_some()
    }

    fn waiting(&self, out: &mut dyn core::fmt::Write, id: u16, name: &str, from: usize) -> Result<&'static str> {
        let a = self.attachment.as_ref().ok_or(Bad)?;
        if self.initialized() || a.waiting != Some(id) || self.calls[from..].iter().any(|&c| c != 0)
        {
            return Err(Bad);
        }
        writeln!(out, " waiting={id} {}", name.escape_default()).map_err(|_| Bad)?;
        Ok("inside")
    }

    pub(in crate::activity::prologue) fn report(
        &self,
        start: &ProviderStart,
        out: &mut dyn core::fmt::Write,
    ) -> Result<&'static str> {
        if self.detached == self.attachment.is_some() || self.calls[..2].contains(&0) {
            return Err(Bad);
        }
        let ([init, ctor], attach) = start.ids();
        let (mut columns, mut files, mut maps) = (0, 0, 0);
        for (index, object) in self.objects.iter().enumerate() {
            match object {
                Object::Strings(items) => columns += items.len(),
                Object::File(path) if !path.is_empty() => {
                    if self.fields.values().any(|v| *v == Value::Object(index)) {
                        files += 1;
                    }
                }
                Object::PathParts([Some(_)]) if self.pull.opened() => {}
                Object::Map(map) if !map.is_empty() && self.owns_roots(index, map) => {}
                Object::Map(map) => {
                    if self.fields.values().any(|v| *v == Value::Object(index)) {
                        if !map.is_empty() {
                            self.checked_attach(start)?;
                            let cache = start.cache.as_ref().ok_or(Bad)?;
                            if self.fields.get(&cache.field) != Some(&Value::Object(index)) {
                                return Err(Bad);
                            }
                        }
                        maps += 1;
                    } else if !map.is_empty() {
                        return Err(Bad);
                    }
                }
                Object::Strategy(strategy) if start.parser.is_some() && strategy.ready() => {}
                Object::ResolvedInfo(_) if start.parser.is_some() => {}
                Object::Bundle(id) | Object::XmlParser(id) if *id == self.resolved()? => {}
                Object::Authorities(names)
                    if self
                        .attachment
                        .as_ref()
                        .is_some_and(|a| names.len() == 1 && names[0] == a.authority) => {}
                _ => return Err(Bad),
            }
        }
        write!(out,"APK prologue provider constructed clinit={init} calls={} steps={} init={ctor} calls={} steps={} writes={} strings={columns} files={files} maps={maps}",
            self.calls[0],self.steps[0],self.calls[1],self.steps[1],self.writes).map_err(|_|Bad)?;
        let (Some(a), Some(binding)) = (&self.attachment, &start.binding) else {
            if self.attachment.is_some()
                || start.binding.is_some()
                || self.calls[2..].iter().any(|&n| n != 0)
            {
                return Err(Bad);
            }
            writeln!(out, " detached=true waiting={attach}").map_err(|_| Bad)?;
            return Ok("before");
        };
        if self.calls[..4].contains(&0) || self.returned.is_some() {
            return Err(Bad);
        }
        write!(out,"\nAPK prologue provider attachInfo={attach} calls={} steps={} uid={} super_bound=true onCreate={} calls={} steps={} returned={}",
            self.calls[3],self.steps[3],a.uid,start.create_id(),self.calls[2],self.steps[2],a.created.ok_or(Bad)?).map_err(|_|Bad)?;
        let Some(cache) = &start.cache else {
            if a.monitor.is_some() {
                return Err(Bad);
            }
            out.write_str(" monitor_held=false").map_err(|_| Bad)?;
            return self.waiting(out, binding.strategy, &binding.strategy_name, 4);
        };
        if self.calls[4] == 0 {
            return Err(Bad);
        }
        if self.initialized() {
            self.checked_attach(start)?;
        } else if a.miss.is_none() || a.miss != a.monitor {
            return Err(Bad);
        }
        writeln!(
            out,
            " monitor_released=true invoked={} {}",
            binding.strategy,
            binding.strategy_name.escape_default()
        )
        .map_err(|_| Bad)?;
        write!(
            out,
            "APK prologue provider cache={} calls={} steps={} hit=false monitor_held={}",
            binding.strategy,
            self.calls[4],
            self.steps[4],
            a.monitor.is_some()
        )
        .map_err(|_| Bad)?;
        let Some(link) = &start.parser else {
            return self.waiting(out, cache.parse, &cache.parse_name, 5);
        };
        if self.calls[5..7].contains(&0) {
            return Err(Bad);
        }
        writeln!(
            out,
            " invoked={} {}",
            cache.parse,
            cache.parse_name.escape_default()
        )
        .map_err(|_| Bad)?;
        write!(out,"APK prologue provider parser={} calls={} steps={} init={} calls={} steps={} resolved={:#010x}",
            cache.parse,self.calls[6],self.steps[6],link.init,self.calls[5],self.steps[5],self.resolved()?).map_err(|_|Bad)?;
        let Some(xml) = &link.xml else {
            return self.waiting(out, link.metadata, &link.metadata_name, 7);
        };
        if self.calls[7] == 0 {
            return Err(Bad);
        }
        writeln!(
            out,
            " invoked={} {}",
            link.metadata,
            link.metadata_name.escape_default()
        )
        .map_err(|_| Bad)?;
        write!(
            out,
            "APK prologue provider metadata={} calls={} steps={} parser_returned=true next={} ",
            link.metadata, self.calls[7], self.steps[7], xml.next
        )
        .map_err(|_| Bad)?;
        self.pull.report(out)?;
        let Some(builder) = &link.builder else {
            let id = a.waiting.ok_or(Bad)?;
            let Some(XmlApi::BuildPath(name)) = link.bindings.get(&usize::from(id)) else {
                return Err(Bad);
            };
            return self.waiting(out, id, name, 8);
        };
        let Some(XmlApi::BuildPath(name)) = link.bindings.get(&usize::from(builder.id)) else {
            return Err(Bad);
        };
        if self.calls[8] == 0 {
            return Err(Bad);
        }
        writeln!(out, " invoked={} {}", builder.id, name.escape_default()).map_err(|_| Bad)?;
        write!(
            out,
            "APK prologue provider builder={} calls={} steps={} file_returned=true",
            builder.id, self.calls[8], self.steps[8]
        )
        .map_err(|_| Bad)?;
        let Some(root) = &link.root else {
            self.file(self.built.ok_or(Bad)?)?;
            let id = a.waiting.ok_or(Bad)?;
            let Some(XmlApi::AddRoot(name)) = link.bindings.get(&usize::from(id)) else {
                return Err(Bad);
            };
            return self.waiting(out, id, name, 9);
        };
        let Some(XmlApi::AddRoot(name)) = link.bindings.get(&usize::from(root.id)) else {
            return Err(Bad);
        };
        if self.calls[9] == 0 || self.inserted == 0 {
            return Err(Bad);
        }
        self.checked_attach(start)?;
        writeln!(out, " invoked={} {}", root.id, name.escape_default()).map_err(|_| Bad)?;
        writeln!(out,"APK prologue provider addRoot={} calls={} steps={} roots={} cached=true strategy_field={} attach_returned=true",
            root.id,self.calls[9],self.steps[9],self.inserted,self.attached.ok_or(Bad)?).map_err(|_|Bad)?;
        // These names belong to the checked XML and the private Android
        // namespace. Do not consult or print any native filesystem path.
        let index = self.root_map(self.cached.ok_or(Bad)?)?;
        let Some(Object::Map(roots)) = self.objects.get(index) else {
            return Err(Bad);
        };
        for (key, &value) in roots {
            writeln!(
                out,
                "APK prologue provider root={} android_path={}",
                key.escape_default(),
                self.file(value)?.escape_default()
            )
            .map_err(|_| Bad)?;
        }
        self.report_following(start, out)?;
        Ok("after")
    }
}
