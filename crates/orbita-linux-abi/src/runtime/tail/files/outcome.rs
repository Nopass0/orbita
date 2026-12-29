//! Only the resolved operation, broad location and format survive.
//! These categories have no effect on lookup or permission checks.
use super::{History, Operation, Target};
use core::fmt;

// Two bytes per slot, including the Target and the Option niche. Keep
// the low three bits for the operation and the high bits for the format.
#[derive(Clone, Copy)]
pub(super) struct Tagged(u8);

impl Tagged {
    pub(super) fn new(op: Operation, path: &str) -> Self {
        let mode = match op {
            Operation::Open => 1, Operation::Metadata => 2, Operation::Access => 3,
            Operation::AccessRead => 4, Operation::AccessWrite => 5,
            Operation::AccessExec => 6, Operation::AccessMixed => 7,
        };
        Self(kind(path) << 3 | mode)
    }

    fn mode(self) -> u8 { self.0 & 7 }
    fn format(self) -> u8 { self.0 >> 3 }
}

impl fmt::Debug for Tagged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.mode() {
            1 => Operation::Open, 2 => Operation::Metadata, 3 => Operation::Access,
            4 => Operation::AccessRead, 5 => Operation::AccessWrite,
            6 => Operation::AccessExec, _ => Operation::AccessMixed,
        }.fmt(f)
    }
}

fn kind(path: &str) -> u8 {
    let Some((_, ext)) = path.rsplit('/').next().and_then(|s| s.rsplit_once('.')) else {
        return 0;
    };
    match ext {
        "conf" | "ini" | "cfg" => 1,
        "json" => 2,
        "pak" => 3,
        "dat" => 4,
        "bin" => 5,
        "so" => 6,
        "asar" => 7,
        "ttf" | "woff" | "otf" | "ttc" => 8,
        "xml" => 9,
        "db" | "sqlite" => 10,
        _ => 0,
    }
}

impl History {
    // Break down only the preclassified proc family. Zero means unrelated.
    // This deliberately skips names, paths, descriptor numbers and task ids.
    pub(in crate::runtime) fn proc_kinds(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use Target::*;
        let mut separator = "";
        for i in 0..self.entries.len() {
            let index = (self.next as usize + i) % self.entries.len();
            let Some((op, target)) = self.entries[index] else { continue };
            let kind = match target {
                Proc => 1, TaskList => 2, Task => 3, Files => 4, Status => 5,
                Namespace => 6, UserMap => 7, ProcOther => 8, _ => 0,
            };
            write!(f, "{separator}{}/{kind}", op.mode())?;
            separator = ",";
        }
        if separator.is_empty() { f.write_str("-")?; }
        Ok(())
    }

    pub(in crate::runtime) fn numbers(&self, f: &mut fmt::Formatter<'_>, limit: usize) -> fmt::Result {
        use Target::*;
        let mut separator = "";
        for i in self.entries.len().saturating_sub(limit)..self.entries.len() {
            let index = (self.next as usize + i) % self.entries.len();
            let Some((op, target)) = self.entries[index] else { continue };
            let mode = op.mode();
            let location = match target {
                Proc | TaskList | Task | Files | Status | Namespace | UserMap | ProcOther => 1,
                Drm | Cpu | System | Device => 2,
                Program | ProgramDir | ProgramData | Install | Binary => 3,
                ProgramPresent | ProgramAlternate | ProgramCodec | ProgramGraphics | ProgramLibrary => 4,
                Library | SystemPresent | SystemAlternate | SystemCodec | SystemGraphics |
                    SystemLibrary | LibraryDirectory | LibraryData => 5,
                Shared | Release => 6,
                Config => 7,
                Runtime | Temporary => 8,
                Persistent | Home | Profile | UserData | UserCache => 9,
                Other => 0,
            };
            write!(f, "{separator}{mode}/{location}/{}", op.format())?;
            separator = ",";
        }
        if separator.is_empty() { f.write_str("-")?; }
        Ok(())
    }
}
