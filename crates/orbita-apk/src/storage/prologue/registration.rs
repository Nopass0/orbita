//! Explicit registrations for the test desktop. A record is a reference
//! to a user-owned APK, never a trusted copy of its signature or code.
use super::*;
use alloc::boxed::Box;

mod record;
pub(super) use record::Receipt;
#[cfg(feature = "stream-launch")]
pub(super) mod stream;

#[cfg(any(
    test,
    all(
        feature = "startup-probe",
        any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
    )
))]
/// One immutable, verified application plan for a desktop. The source and
/// registration both have revocable OrbitaFS versions. Each explicit open
/// gets a fresh event, native process, fields, handles, fuel and permissions.
#[derive(Default)]
pub struct ProbeSession {
    slot: Option<Box<Slot>>,
}

#[cfg(any(
    test,
    all(
        feature = "startup-probe",
        any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
    )
))]
struct Slot {
    epoch: (usize, u64),
    plan: Bootstrap,
}

#[cfg(any(
    test,
    all(
        feature = "startup-probe",
        any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
    )
))]
impl ProbeSession {
    pub(super) fn dispatch(
        &mut self,
        fs: &mut MemoryVolume,
        uid: u32,
        cwd: &str,
        line: &str,
        run: impl FnOnce(&Bootstrap) -> Result<(u32, String)>,
    ) -> Check<(u32, String)> {
        if self
            .slot
            .as_ref()
            .is_some_and(|s| s.epoch != fs.desktop_epoch())
        {
            self.slot = None;
        }
        // Explicit diagnostics never reuse a registration or a Phone
        // event. Drop the fresh plan and its scoped API with this command.
        #[cfg(feature = "stream-launch")]
        if let Some((request, provider)) = line
            .strip_prefix("apk-prologue --contract ")
            .map(|s| (s, false))
            .or_else(|| {
                line.strip_prefix("apk-prologue --providers ")
                    .map(|s| (s, true))
            })
        {
            let (api, id) = request.split_once(' ').ok_or(Error::Storage)?;
            let level = api.parse::<u8>().map_err(|_| Error::Framework)?;
            if !(4..=20).contains(&level) || format!("{level}") != api {
                return Err(Error::Framework.into());
            }
            let mut plan = record::reopen_kind(fs, uid, id, record::Kind::Installation)?;
            record::current(fs, uid, &plan)?;
            if provider {
                plan.request_provider_contract(level)?;
            } else {
                plan.request_attach_contract(level)?;
            }
            return Ok(run(&plan)?);
        }
        let install = line.strip_prefix("apk-prologue --install ");
        #[cfg(any(test, all(feature = "startup-probe-usb", target_os = "uefi")))]
        let install = match line {
            "apk-prologue --install-usb" => Some(usb::selected(fs, uid)?),
            _ => install,
        };
        if let Some(path) = install {
            let mut plan = prepare_file(fs, uid, cwd, path, true)?;
            let files = plan.loader()?.files;
            let size = plan.attach.as_ref().ok_or(Error::Storage)?.source.size;
            record::publish(fs, uid, &mut plan, record::Kind::Registration)?;
            let message = format!(
                "APK registration added {} version={} dex={files} bytes={size} uid={uid}. Original file retained. No entry.",
                plan.package, plan.version_code
            );
            self.keep(fs, plan);
            return Ok((0, message));
        }
        if let Some(id) = line.strip_prefix("apk-prologue --remove ") {
            record::remove(fs, uid, id, record::Kind::Registration)?;
            if self.contains(id) {
                self.slot = None;
            }
            return Ok((
                0,
                format!("APK registration removed {id} uid={uid}. Original file untouched."),
            ));
        }
        if let Some(id) = line.strip_prefix("apk-prologue --open ") {
            let reused = self.contains(id);
            if !reused {
                let plan = record::reopen(fs, uid, id)?;
                self.keep(fs, plan);
            }
            let plan = &self.slot.as_ref().ok_or(Error::Changed)?.plan;
            // No register or foreign method is entered before the active
            // owner, both live versions and the signed directory agree.
            record::current(fs, uid, plan)?;
            let (status, report) = run(plan)?;
            return Ok((
                status,
                format!(
                    "APK registration open {id} version={} uid={uid} reused={reused}\n{report}",
                    plan.version_code,
                ),
            ));
        }
        let plan = prepare(fs, uid, cwd, line)?;
        Ok(run(&plan)?)
    }

    fn contains(&self, id: &str) -> bool {
        self.slot.as_ref().is_some_and(|s| s.plan.package == id)
    }

    fn keep(&mut self, fs: &MemoryVolume, plan: Bootstrap) {
        self.slot = Some(Box::new(Slot {
            epoch: fs.desktop_epoch(),
            plan,
        }));
    }
}

#[cfg(test)]
mod tests;
