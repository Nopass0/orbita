//! The module token denotes a built-in service of this process only. Names
//! select existing native operations. There is no DLL file or external resolver.
use super::{Memory, Reply, Result};

const ADVAPI: u64 = 0x7fff_0000; // Opaque HMODULE, outside both user layouts.

const ADVAPI_NAME: &[u8] = b"advapi32.dll";
pub(super) const RANDOM_NAME: &[u8] = b"SystemFunction036";

#[derive(Default)]
pub(super) struct Exports {
    random: u64,
    loaded: bool,
    resolved: bool,
}

impl super::Console {
    pub(crate) fn bind_random(&mut self, gate: u64, direct: bool) {
        self.exports = Exports {
            random: gate,
            loaded: direct,
            resolved: direct,
        };
    }

    pub(super) fn load_library_a(&mut self, mem: &Memory, at: u64) -> Result<Reply> {
        let Ok(name) = mem.text(at, ADVAPI_NAME.len() + 1, false) else {
            return self.failure(126); // ERROR_MOD_NOT_FOUND
        };
        if self.exports.random == 0
            || !(name.eq_ignore_ascii_case(b"advapi32") || name.eq_ignore_ascii_case(ADVAPI_NAME))
        {
            return self.failure(126);
        }
        self.exports.loaded = true;
        Ok(Reply::Value(ADVAPI))
    }

    pub(super) fn get_proc_address(&mut self, mem: &Memory, module: u64, at: u64) -> Result<Reply> {
        if module != ADVAPI || !self.exports.loaded {
            return self.failure(126);
        }
        // GetProcAddress also takes low-word ordinals. None are exported.
        if at <= u16::MAX as u64 || mem.text(at, RANDOM_NAME.len() + 1, false) != Ok(RANDOM_NAME) {
            return self.failure(127); // ERROR_PROC_NOT_FOUND
        }
        self.exports.resolved = true;
        Ok(Reply::Value(self.exports.random))
    }

    pub(super) fn system_random(&self, mem: &mut Memory, out: u64, count: u64) -> Result<Reply> {
        // BOOLEAN is the entire result. A partial fill is never a success.
        let ok = self.exports.resolved && mem.random_into(out, count as u32 as usize);
        Ok(Reply::Value(u64::from(ok)))
    }
}
