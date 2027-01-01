//! Count published objects and completed calls, never configured slots.
use super::*;

impl State {
    pub(in crate::activity::prologue::provider::next::counter::indexed) fn report_profiles(
        &self,
        link: &Following,
        p: &Progress,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let counter = link.counter.as_ref().ok_or(Bad)?;
        let second = &counter.layouts[1];
        let b = p.ready(1)?;
        let f = counter.factory.as_ref().ok_or(Bad)?;
        let profile = counter.profile.as_ref().ok_or(Bad)?;
        let n = p.ready(0)?.array()?.len();
        let total = p.profile.total.ok_or(Bad)?;
        let returned = self
            .following
            .as_ref()
            .and_then(|r| r.finished)
            .ok_or(Bad)?;
        if self.calls[15..22].contains(&0)
            || p.factory.locked
            || p.factory.waiting.is_some()
            || p.factory.result.is_some()
            || p.factory.items.len() != n
            || !p.profile.idle()
            || p.profile.records.len() != n
            || p.profile.checked.len() != n
            || p.profile.hits != n
            || p.index != n.checked_sub(1)
        {
            return Err(Bad);
        }
        for i in 0..n {
            if p.slot(i)? != Run::handle(i)?
                || p.profile_slot(i)? != Value::Object(FIRST_PROFILE + i)
            {
                return Err(Bad);
            }
        }
        writeln!(out,"APK prologue provider class={}/{} clinit={} calls={} steps={} field={} slots={} integers={} invoking={}/{}",
            link.file,second.ty,second.init,self.calls[14],self.steps[14],b.field,b.array()?.len(),b.values.len()-1,link.file,counter.target).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider factory={} calls={} steps={} constructor={} calls={} steps={} field={} objects={} hits={} monitor_held=false",
            counter.target,self.calls[15],self.steps[15],f.constructor,self.calls[16],self.steps[16],f.field,p.factory.items.len(),p.profile.hits).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider invoking=1/{} target={}/{} {} calls={} steps={} invoking={}/{} target=1/{} {}",
            f.config_reference,link.file,f.config,f.name.escape_default(),self.calls[17],self.steps[17],link.file,f.request,f.target,f.target_name.escape_default()).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider factory={} calls={} steps={} constructor={} calls={} steps={} objects={} monitor_held=false",
            f.target,self.calls[18],self.steps[18],profile.constructor,self.calls[19],self.steps[19],p.profile.records.len()).map_err(|_|Bad)?;
        writeln!(
            out,
            "APK prologue provider base={} calls={} steps={} fields={} index={} instance={}",
            profile.parent,
            self.calls[20],
            self.steps[20],
            profile.defaults().count(),
            profile.parent_index,
            profile.parent_item
        )
        .map_err(|_| Bad)?;
        writeln!(out,"APK prologue provider predicate={} {} calls={} steps={} lock={} field={} checked={} active={} onCreate={} returned={}",
            profile.query,profile.name.escape_default(),self.calls[21],self.steps[21],profile.lock,profile.tested,p.profile.checked.len(),total,link.create,returned).map_err(|_|Bad)?;
        Ok(())
    }
}
