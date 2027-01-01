//! Optional evidence for a sealed bundle. Keep only fixed categories.
//! No name, path, file descriptor, position or return value is retained.
use core::fmt;

#[derive(Default)]
pub(in crate::runtime) struct Assets {
    masks: [u16; 5],
    pending: Option<bool>,
    selected: u16,
}

fn asset(path: &str) -> u16 {
    let Some(relative) = path.strip_prefix("/opt/Discord/") else {
        return 0;
    };
    let leaf = relative.rsplit('/').next().unwrap_or_default();
    let index = match relative {
        "resources/app.asar" => 0,
        "resources/default_app.asar" => 1,
        "resources/app" | "resources/app/package.json" => 2,
        "resources/build_info.json" => 3,
        "chrome_crashpad_handler" => 4,
        "chrome-sandbox" => 5,
        "libEGL.so" | "libGLESv2.so" | "libvk_swiftshader.so" | "libvulkan.so.1" => 6,
        _ if leaf == "updater.node" => 7,
        _ if leaf == "updater_launcher" => 8,
        _ if leaf.ends_with(".node") => 9,
        _ if relative.starts_with("resources/app.asar.unpacked/") => 10,
        _ if leaf.ends_with(".asar") => 11,
        _ => return 0,
    };
    1 << index
}

impl Assets {
    // Dispatch starts this record only after the syscall filter accepted
    // the primary process. No child or unbound program can add a class.
    pub(in crate::runtime) fn begin(&mut self, number: u64) {
        self.pending = Some(matches!(number, 2 | 257));
        self.selected = 0;
    }

    pub(in crate::runtime) fn resolved(&mut self, path: &str) {
        if self.pending.is_some() {
            self.selected = asset(path);
        }
    }

    pub(in crate::runtime) fn complete(&mut self, error: Option<i32>) {
        let Some(open) = self.pending.take() else {
            return;
        };
        let index = match error {
            None => usize::from(open),
            Some(2) => 2,
            Some(1 | 13) => 3,
            Some(_) => 4,
        };
        self.masks[index] |= core::mem::take(&mut self.selected);
    }

    pub(in crate::runtime) fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.masks != [0; 5] {
            let [stat, open, absent, denied, error] = self.masks;
            write!(f, " assets={stat}/{open}/{absent}/{denied}/{error}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        runtime::{Machine, Registers},
        store::{
            Store,
            desktop::file::{DesktopFile, tests::Synthetic},
        },
    };
    use alloc::{rc::Rc, string::ToString, vec};

    #[test]
    fn complete_calls_do_not_mix_categories_or_consume_stale_names() {
        let mut a = Assets::default();
        a.resolved("/opt/Discord/resources/app.asar");
        a.complete(None);
        a.begin(4);
        a.complete(Some(2));
        assert_eq!(a.masks, [0; 5]);
        for (op, path, errno) in [
            (4, "/opt/Discord/resources/app.asar", None),
            (257, "/opt/Discord/resources/app.asar", None),
            (
                2,
                "/opt/Discord/resources/app.asar.unpacked/private/updater.node",
                Some(2),
            ),
            (332, "/opt/Discord/chrome_crashpad_handler", Some(13)),
            (262, "/opt/Discord/private.node", Some(5)),
            (4, "/opt/Discord-other/resources/app.asar", Some(2)),
            (2, "/home/user/updater.node", Some(1)),
        ] {
            a.begin(op);
            a.resolved(path);
            a.complete(errno);
            a.complete(Some(1));
        }
        assert_eq!(a.masks, [1, 1, 128, 16, 512]);
        assert!(core::mem::size_of::<Assets>() <= 14);
    }

    #[test]
    fn only_an_attached_origin_counts_resolved_lookups_and_their_actual_result() {
        let mut fs = Store::new();
        fs.insert("/opt/Discord/resources/app.asar", vec![0x41; 24]);
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let call = |m: &mut Machine<'_>, n, args| {
            m.dispatch(
                &mut Registers {
                    rax: n,
                    ..Default::default()
                },
                args,
            )
            .unwrap()
        };
        m.vm.write(p, b"/opt/Discord/resources/app.asar\0").unwrap();
        assert_eq!(call(&mut m, 4, [p, p + 128, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.tail.origin.masks, [0; 5]);
        m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
        assert_eq!(call(&mut m, 4, [p, p + 128, 0, 0, 0, 0]), Ok(0));
        call(&mut m, 2, [p, 0, 0, 0, 0, 0]).unwrap();
        m.vm.write(p, b"/opt/Discord/resources/private-1234/updater.node\0")
            .unwrap();
        assert_eq!(call(&mut m, 257, [(-100i64) as u64, p, 0, 0, 0, 0]), Err(2));
        assert!(call(&mut m, 4, [0, p + 128, 0, 0, 0, 0]).is_err());
        let report = m.tail.outcome(m.family.current_lookups()).to_string();
        assert!(report.ends_with(" assets=1/1/128/0/0"), "{report}");
        assert!(!report.contains("1234") && !report.contains("Discord"));
    }
}
