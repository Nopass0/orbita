//! Packed, NUL-terminated process arguments and environment for native guests.
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

static NEXT_PID: AtomicU32 = AtomicU32::new(1);

/// Shared PID namespace for fork, exec launch packets and synchronous spawn.
pub fn allocate_pid() -> Option<u32> {
    NEXT_PID.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| {
        (id <= i32::MAX as u32).then_some(id + 1)
    }).ok()
}

/// Maximum size of each packed string list.
pub const SECTION_MAX: usize = 32768;
/// Two string lists, a header and a UTF-8 absolute directory.
pub const LAUNCH_MAX: usize = 12 + 2 * SECTION_MAX + 4096;

/// Output policy of one synchronously launched child.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Destination {
    /// Write through the parent's corresponding channel.
    Inherit,
    /// Retain bytes for PROCESS_CHILD_OUTPUT.
    Capture,
    /// Discard output.
    Null,
}

/// Per-child routing and captured bytes, kept separate from console logging.
pub struct ChildIo {
    destinations: [Destination; 2],
    /// True for a closed input stream.
    pub null_stdin: bool,
    /// Captured stdout and stderr, in order.
    pub buffers: [Vec<u8>; 2],
}

impl ChildIo {
    /// Legacy launches capture both channels and inherit stdin.
    pub fn legacy() -> Self {
        Self {
            destinations: [Destination::Capture; 2],
            null_stdin: false,
            buffers: Default::default(),
        }
    }

    /// Route a write through nested inherited handles. True means the console owns it.
    pub fn route(stack: &mut [Self], stderr: bool, bytes: &[u8]) -> Result<bool, &'static str> {
        let stream = usize::from(stderr);
        for child in stack.iter_mut().rev() {
            match child.destinations[stream] {
                Destination::Inherit => continue,
                Destination::Null => return Ok(false),
                Destination::Capture => {
                    let out = &mut child.buffers[stream];
                    out.try_reserve(bytes.len())
                        .map_err(|_| "capture allocation failed")?;
                    out.extend_from_slice(bytes);
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// Why a capability mutation was rejected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapabilityError {
    /// Capability number outside 0..=63.
    Invalid,
    /// Current identity/sets do not permit the change.
    PermissionDenied,
}

/// Immutable launch data for a single native address space.
#[derive(Clone)]
pub struct Startup {
    /// Nonzero native process identity, stable across child execution.
    pub pid: u32,
    /// Effective user id (0 is root).
    pub uid: u32,
    /// Effective group id (0 is root).
    pub gid: u32,
    /// Real user id.
    pub real_uid: u32,
    /// Real group id.
    pub real_gid: u32,
    /// Saved set-user-id, used to restore root after a temporary drop.
    pub saved_uid: u32,
    /// Saved set-group-id.
    pub saved_gid: u32,
    /// Permitted capability bitmask at exec.
    pub capabilities: u64,
    /// Effective capability bitmask used for permission checks.
    pub effective_capabilities: u64,
    /// Inheritable capability bitmask preserved across exec.
    pub inheritable_capabilities: u64,
    /// Bounding capability bitmask limiting capabilities gained from files.
    pub bounding_capabilities: u64,
    /// Ambient capability bitmask preserved across unprivileged exec.
    pub ambient_capabilities: u64,
    /// Initial absolute working directory independent of the environment.
    pub cwd: Vec<u8>,
    /// UTF-8 strings separated and terminated by NUL, including `argv[0]`.
    pub arguments: Vec<u8>,
    /// UTF-8 NAME=value entries separated and terminated by NUL.
    pub environment: Vec<u8>,
}

impl Startup {
    /// Builds both sections before any guest state is installed. Rejects embedded
    /// NULs, empty names and either section exceeding 32 KiB.
    pub fn new<'a>(
        name: &str,
        args: impl IntoIterator<Item = &'a str>,
        vars: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self, &'static str> {
        // Count separators before growing. An eight-byte argv[0] used to
        // grow twice just to append its trailing NUL. Keep the iterators
        // single-pass and never reserve for subsequent launches.
        fn append(out: &mut Vec<u8>, key: Option<&str>, text: &str) -> Result<(), &'static str> {
            let prefix = key.map_or(0, |key| key.len() + 1);
            let remaining = (SECTION_MAX - out.len()).saturating_sub(prefix);
            if text.len() >= remaining
                || text.as_bytes().contains(&0)
                || key.is_some_and(|s| s.as_bytes().contains(&0))
            {
                return Err("invalid or oversized process launch data");
            }
            out.try_reserve(prefix + text.len() + 1)
                .map_err(|_| "process launch allocation failed")?;
            if let Some(key) = key {
                out.extend_from_slice(key.as_bytes());
                out.push(b'=');
            }
            out.extend_from_slice(text.as_bytes());
            out.push(0);
            Ok(())
        }
        let mut arguments = Vec::new();
        append(&mut arguments, None, name)?;
        for arg in args {
            append(&mut arguments, None, arg)?;
        }
        let mut environment = Vec::new();
        let mut cwd = "/";
        for (key, value) in vars {
            if key == "PWD" && value.starts_with('/') {
                cwd = value;
            }
            if key.is_empty() || key.contains('=') {
                return Err("invalid environment name");
            }
            append(&mut environment, Some(key), value)?;
        }
        let pid = allocate_pid().ok_or("process id space exhausted")?;
        Ok(Self {
            pid,
            uid: 0,
            gid: 0,
            real_uid: 0,
            real_gid: 0,
            saved_uid: 0,
            saved_gid: 0,
            capabilities: 0,
            effective_capabilities: 0,
            inheritable_capabilities: 0,
            bounding_capabilities: u64::MAX,
            ambient_capabilities: 0,
            cwd: cwd.as_bytes().to_vec(),
            arguments,
            environment,
        })
    }

    /// Attach an effective user/group identity to this launch.
    pub fn with_identity(mut self, uid: u32, gid: u32) -> Self {
        self.uid = uid;
        self.gid = gid;
        self.real_uid = uid;
        self.real_gid = gid;
        self.saved_uid = uid;
        self.saved_gid = gid;
        self
    }

    /// Apply set-user-ID/set-group-ID executable bits before launch.
    /// Real ids stay unchanged; effective and saved ids take the file owner.
    pub fn apply_setid(&mut self, owner_uid: u32, owner_gid: u32, mode: u32) {
        if mode & 0o4000 != 0 {
            self.uid = owner_uid;
            self.saved_uid = owner_uid;
        }
        if mode & 0o2000 != 0 {
            self.gid = owner_gid;
            self.saved_gid = owner_gid;
        }
    }

    /// Apply Linux-style exec-time capability transformation:
    ///   ambient'   = privileged file ? 0 : old ambient
    ///   permitted' = (old inheritable & file inheritable)
    ///              | (file permitted & old bounding) | ambient'
    ///   effective' = file effective ? permitted' : ambient'
    /// A privileged file has setuid/setgid bits or non-empty file capabilities.
    /// The inheritable and bounding sets are preserved.
    pub fn apply_exec_capabilities(&mut self, permitted: u64, inheritable: u64,
                                   effective: bool, privileged: bool) {
        let ambient = if privileged { 0 } else { self.ambient_capabilities };
        let new_permitted = (self.inheritable_capabilities & inheritable)
            | (permitted & self.bounding_capabilities)
            | ambient;
        self.capabilities = new_permitted;
        self.effective_capabilities = if effective { new_permitted } else { ambient };
        self.ambient_capabilities = ambient;
    }

    /// Backward-compatible wrapper: non-empty file capability sets make the
    /// file privileged (and therefore clear ambient capabilities).
    pub fn apply_file_capabilities(&mut self, permitted: u64, inheritable: u64,
                                   effective: bool) {
        let privileged = permitted != 0 || inheritable != 0;
        self.apply_exec_capabilities(permitted, inheritable, effective, privileged);
    }

    /// Apply a capability-set replacement request. `root` is true for uid 0;
    /// effective must stay inside permitted, new permitted bits must be inside
    /// the bounding set and ambient bits missing from the new permitted or
    /// inheritable sets are dropped automatically.
    pub fn replace_capability_sets(
        &mut self, permitted: u64, effective: u64, inheritable: u64, root: bool,
    ) -> Result<(), CapabilityError> {
        if effective & !permitted != 0 {
            return Err(CapabilityError::PermissionDenied);
        }
        let gained = permitted & !self.capabilities;
        if gained & !self.bounding_capabilities != 0 {
            return Err(CapabilityError::PermissionDenied);
        }
        if !root
            && (permitted & !self.capabilities != 0
                || inheritable & !(self.inheritable_capabilities | permitted) != 0)
        {
            return Err(CapabilityError::PermissionDenied);
        }
        self.capabilities = permitted;
        self.effective_capabilities = effective;
        self.inheritable_capabilities = inheritable;
        self.ambient_capabilities &= permitted & inheritable;
        Ok(())
    }

    /// Drop one capability from the bounding set (irreversible) and from the
    /// ambient set. Requires uid 0 or effective CAP_SETPCAP (bit 8).
    pub fn drop_bounding_capability(&mut self, capability: u32, root: bool) -> Result<(), CapabilityError> {
        if capability > 63 {
            return Err(CapabilityError::Invalid);
        }
        if !root && self.effective_capabilities & (1u64 << 8) == 0 {
            return Err(CapabilityError::PermissionDenied);
        }
        let mask = !(1u64 << capability);
        self.bounding_capabilities &= mask;
        self.ambient_capabilities &= mask;
        Ok(())
    }

    /// Add one capability to the ambient set; it must already be present in
    /// the permitted, inheritable and bounding sets.
    pub fn ambient_raise(&mut self, capability: u32) -> Result<(), CapabilityError> {
        if capability > 63 {
            return Err(CapabilityError::Invalid);
        }
        let bit = 1u64 << capability;
        if self.capabilities & bit == 0
            || self.inheritable_capabilities & bit == 0
            || self.bounding_capabilities & bit == 0
        {
            return Err(CapabilityError::PermissionDenied);
        }
        self.ambient_capabilities |= bit;
        Ok(())
    }

    /// Remove one capability from the ambient set; clearing an absent bit is fine.
    pub fn ambient_lower(&mut self, capability: u32) -> Result<(), CapabilityError> {
        if capability > 63 {
            return Err(CapabilityError::Invalid);
        }
        self.ambient_capabilities &= !(1u64 << capability);
        Ok(())
    }

    /// Clear every ambient capability.
    pub fn ambient_clear(&mut self) {
        self.ambient_capabilities = 0;
    }

    /// Decode PROCESS_SPAWN_EX. The fixed header holds little-endian argv/env
    /// lengths, stdout/stderr modes, closed-stdin flag and one reserved byte.
    /// The trailing absolute path is independent of PWD, even under env_clear.
    pub fn decode_launch(data: &[u8]) -> Result<(Self, ChildIo), &'static str> {
        if !(12..=LAUNCH_MAX).contains(&data.len()) || data[11] != 0 || data[10] > 1 {
            return Err("invalid launch header");
        }
        let argv = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
        let env = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        if argv == 0 || argv > SECTION_MAX || env > SECTION_MAX || 12 + argv + env >= data.len() {
            return Err("invalid launch lengths");
        }
        let (args, tail) = data[12..].split_at(argv);
        let (environment, cwd) = tail.split_at(env);
        if !cwd.starts_with(b"/")
            || cwd.len() > 4096
            || cwd.contains(&0)
            || core::str::from_utf8(cwd).is_err()
        {
            return Err("invalid working directory");
        }
        let packed = core::str::from_utf8(args)
            .map_err(|_| "invalid argv")?
            .strip_suffix('\0')
            .ok_or("unterminated argv")?;
        let mut fields = packed.split('\0');
        let name = fields.next().ok_or("missing program")?;
        if name.is_empty() {
            return Err("empty program");
        }
        let mode = |byte| match byte {
            0 => Ok(Destination::Inherit),
            1 => Ok(Destination::Capture),
            2 => Ok(Destination::Null),
            _ => Err("invalid output mode"),
        };
        let io = ChildIo {
            destinations: [mode(data[8])?, mode(data[9])?],
            null_stdin: data[10] == 1,
            buffers: Default::default(),
        };
        let mut start = Self::with_packed_environment(name, fields, environment)?;
        start.cwd = cwd.to_vec();
        Ok((start, io))
    }

    /// Builds startup data, inheriting an already packed environment.
    ///
    /// The environment is a NUL-terminated sequence of `NAME=value` entries
    /// (the PROCESS_START section format); an empty slice means no variables.
    pub fn with_packed_environment<'a>(
        name: &str,
        args: impl IntoIterator<Item = &'a str>,
        environment: &[u8],
    ) -> Result<Self, &'static str> {
        let mut startup = Self::new(name, args, [])?;
        if environment.is_empty() {
            return Ok(startup);
        }
        if environment.len() > SECTION_MAX || environment.last() != Some(&0) {
            return Err("unterminated environment");
        }
        for entry in environment[..environment.len() - 1].split(|byte| *byte == 0) {
            if let Some(dir) = entry.strip_prefix(b"PWD=") {
                if dir.starts_with(b"/") {
                    startup.cwd = dir.to_vec();
                }
            }
            match entry.iter().position(|byte| *byte == b'=') {
                Some(0) | None => return Err("invalid environment entry"),
                Some(_) => {}
            }
            if core::str::from_utf8(entry).is_err() {
                return Err("non-UTF-8 environment entry");
            }
        }
        startup.environment = environment.to_vec();
        Ok(startup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn setid_bits_change_effective_and_saved_ids() {
        let mut start = Startup::new("app", [], []).unwrap();
        start.apply_setid(1000, 2000, 0o6755);
        assert_eq!((start.real_uid, start.uid, start.saved_uid), (0, 1000, 1000));
        assert_eq!((start.real_gid, start.gid, start.saved_gid), (0, 2000, 2000));
        start.apply_setid(3000, 4000, 0o4755);
        assert_eq!((start.real_gid, start.gid, start.saved_gid), (0, 2000, 2000));
        assert_eq!((start.uid, start.saved_uid), (3000, 3000));
        start.apply_setid(5000, 6000, 0o0755);
        assert_eq!((start.uid, start.saved_uid), (3000, 3000));
        assert_eq!((start.gid, start.saved_gid), (2000, 2000));
    }
    #[test]
    fn file_capabilities_become_effective_only_with_the_file_bit() {
        let mut start = Startup::new("app", [], []).unwrap();
        start.apply_file_capabilities(1 << 1, 1 << 3, false);
        assert_eq!(start.capabilities, 1 << 1);
        assert_eq!(start.effective_capabilities, 0);
        assert_eq!(start.inheritable_capabilities, 0);

        let mut start = Startup::new("app", [], []).unwrap();
        start.inheritable_capabilities = (1 << 1) | (1 << 3);
        start.apply_file_capabilities(1 << 5, 1 << 3, true);
        assert_eq!(start.capabilities, (1 << 3) | (1 << 5));
        assert_eq!(start.effective_capabilities, start.capabilities);
        assert_eq!(start.inheritable_capabilities, (1 << 1) | (1 << 3));

        let mut start = Startup::new("app", [], []).unwrap();
        start.apply_file_capabilities(0, 0, true);
        assert_eq!(start.capabilities, 0);
        assert_eq!(start.effective_capabilities, 0);
    }

    #[test]
    fn launch_preserves_empty_args_and_values() {
        let s = Startup::new("app", ["", "a b"], [("X", ""), ("Y", "a=b")]).unwrap();
        assert_eq!(s.arguments, b"app\0\0a b\0");
        assert_eq!(s.environment, b"X=\0Y=a=b\0");
    }
    #[test]
    fn launch_rejects_ambiguous_or_oversized_input() {
        assert!(Startup::new("app", ["a\0b"], []).is_err());
        assert!(Startup::new("app", [], [("", "x")]).is_err());
        assert!(Startup::new("app", [], [("a=b", "x")]).is_err());
        assert!(Startup::new(&"x".repeat(32768), [], []).is_err());
    }
    #[test]
    fn launch_accounts_for_separators_at_growth_and_section_boundaries() {
        for name in ["abcd123", "abcdefgh", "abcdefghi", "абвг"] {
            let start = Startup::new(name, ["", "א"], [("PWD", "/home"), ("ABC", "")]).unwrap();
            assert_ne!(start.pid, 0);
            let bytes = name.len();
            assert_eq!(&start.arguments[..bytes], name.as_bytes());
            assert_eq!(&start.arguments[bytes..], "\0\0א\0".as_bytes());
            assert_eq!(start.environment, b"PWD=/home\0ABC=\0");
            assert_eq!(start.cwd, b"/home");
        }
        let full = "a".repeat(SECTION_MAX - 1);
        let value = &full[2..];
        let start = Startup::new(&full, [], [("K", value)]).unwrap();
        assert_eq!(start.arguments.len(), SECTION_MAX);
        assert_eq!(start.arguments.last(), Some(&0));
        assert_eq!(start.environment.len(), SECTION_MAX);
        assert_eq!(start.environment.last(), Some(&0));
        assert!(Startup::new(&full, [""], []).is_err());
        assert!(Startup::new("x", [], [("KK", value)]).is_err());
        assert!(Startup::new("x", [], [("K", value), ("Y", "")]).is_err());
        assert!(Startup::new("x", [], [("K\0", "")]).is_err());
        assert!(Startup::new("x", [], [("K", "a\0b")]).is_err());
    }

    #[test]
    fn packed_environment_is_inherited_and_validated() {
        let inherited = Startup::with_packed_environment("child", ["a"], b"PWD=/\0X=y\0").unwrap();
        assert_eq!(inherited.arguments, b"child\0a\0");
        assert_eq!(inherited.environment, b"PWD=/\0X=y\0");
        assert!(
            Startup::with_packed_environment("child", [], b"")
                .unwrap()
                .environment
                .is_empty()
        );
        assert!(Startup::with_packed_environment("child", [], b"PWD=/").is_err());
        assert!(Startup::with_packed_environment("child", [], b"=bad\0").is_err());
        assert!(Startup::with_packed_environment("child", [], b"name\0").is_err());
    }
}

#[cfg(test)]
mod launch_tests {
    use super::*;

    fn packet() -> Vec<u8> {
        let mut data = Vec::from([6, 0, 0, 0, 4, 0, 0, 0, 1, 2, 1, 0]);
        data.extend_from_slice(b"app\0\0\0K=v\0/home");
        data
    }

    #[test]
    fn empty_arguments_and_separate_directory() {
        let (start, io) = Startup::decode_launch(&packet()).unwrap();
        assert_eq!(start.arguments, b"app\0\0\0");
        assert_eq!(start.environment, b"K=v\0");
        assert_eq!(start.cwd, b"/home");
        assert!(io.null_stdin);
        assert_ne!(start.pid, 0);
        assert_ne!(start.pid, Startup::new("next", [], []).unwrap().pid);
    }

    #[test]
    fn malformed_launch_is_rejected() {
        let data = packet();
        for end in 0..=22 {
            assert!(Startup::decode_launch(&data[..end]).is_err());
        }
        for (at, value) in [
            (3, 255),
            (7, 255),
            (8, 3),
            (9, 3),
            (10, 2),
            (11, 1),
            (12, 0),
            (17, 1),
            (19, 0),
            (21, 1),
            (22, 46),
            (23, 255),
            (24, 0),
        ] {
            let mut bad = data.clone();
            bad[at] = value;
            assert!(Startup::decode_launch(&bad).is_err(), "byte {at}");
        }
    }

    #[test]
    fn env_clear_does_not_reset_cwd() {
        let mut data = packet();
        data[4] = 0;
        data.drain(18..22);
        let (start, _) = Startup::decode_launch(&data).unwrap();
        assert_eq!(start.cwd, b"/home");
        assert!(start.environment.is_empty());
        assert!(Startup::with_packed_environment("x", [], &b"K=x\0".repeat(8193)).is_err());
    }

    #[test]
    fn inherited_binary_capture_and_null_stream_are_independent() {
        let (_, outer) = Startup::decode_launch(&packet()).unwrap();
        let mut data = packet();
        data[8] = 0;
        data[9] = 1;
        let (_, inner) = Startup::decode_launch(&data).unwrap();
        let mut stack = [outer, inner];
        assert!(!ChildIo::route(&mut stack, false, b"\0\xff").unwrap());
        assert!(!ChildIo::route(&mut stack, true, b"inner").unwrap());
        assert!(!ChildIo::route(&mut stack[..1], true, b"ignored").unwrap());
        assert_eq!(stack[0].buffers[0], b"\0\xff");
        assert!(stack[0].buffers[1].is_empty());
        assert_eq!(stack[1].buffers[1], b"inner");
        assert!(ChildIo::route(&mut [], false, b"console").unwrap());
    }

    #[test]
    fn bounding_set_masks_file_capabilities() {
        let mut start = Startup::new("app", [], []).unwrap();
        start.bounding_capabilities = (1 << 1) | (1 << 3);
        start.inheritable_capabilities = (1 << 1) | (1 << 3);
        start.apply_exec_capabilities((1 << 1) | (1 << 5), 1 << 3, true, true);
        assert_eq!(start.capabilities, (1 << 1) | (1 << 3));
        assert_eq!(start.effective_capabilities, (1 << 1) | (1 << 3));
    }

    #[test]
    fn ambient_survives_unprivileged_exec_and_is_cleared_when_privileged() {
        let mut start = Startup::new("app", [], []).unwrap();
        assert_eq!(start.bounding_capabilities, u64::MAX);
        start.capabilities = 1 << 4;
        start.inheritable_capabilities = 1 << 4;
        start.ambient_raise(4).unwrap();
        start.apply_exec_capabilities(0, 0, false, false);
        assert_eq!(start.capabilities, 1 << 4);
        assert_eq!(start.effective_capabilities, 1 << 4);
        assert_eq!(start.ambient_capabilities, 1 << 4);
        // A privileged file clears ambient and effective across exec.
        start.apply_exec_capabilities(0, 0, false, true);
        assert_eq!(start.capabilities, 0);
        assert_eq!(start.effective_capabilities, 0);
        assert_eq!(start.ambient_capabilities, 0);
    }

    #[test]
    fn capability_set_invariants_and_ambient_operations() {
        let mut start = Startup::new("app", [], []).unwrap();
        let cap = 1 << 13;
        assert_eq!(start.ambient_raise(13), Err(CapabilityError::PermissionDenied));
        start.replace_capability_sets(cap, cap, cap, true).unwrap();
        start.ambient_raise(13).unwrap();
        assert_eq!(start.ambient_capabilities, cap);
        // Removing the bit from permitted drops it from ambient.
        start.replace_capability_sets(0, 0, cap, true).unwrap();
        assert_eq!(start.ambient_capabilities, 0);
        start.replace_capability_sets(cap, cap, cap, true).unwrap();
        start.ambient_raise(13).unwrap();
        start.ambient_lower(13).unwrap();
        assert_eq!(start.ambient_capabilities, 0);
        start.ambient_raise(13).unwrap();
        start.ambient_clear();
        assert_eq!(start.ambient_capabilities, 0);
        // Bounding drop removes the bit from the bounding and ambient sets.
        start.ambient_raise(13).unwrap();
        start.drop_bounding_capability(13, false).unwrap_err();
        start.drop_bounding_capability(13, true).unwrap();
        assert_eq!(start.bounding_capabilities & cap, 0);
        assert_eq!(start.ambient_capabilities & cap, 0);
        assert_eq!(start.ambient_raise(13), Err(CapabilityError::PermissionDenied));
        start.replace_capability_sets(0, 0, 0, true).unwrap();
        assert_eq!(start.replace_capability_sets(cap, cap, 0, true).unwrap_err(), CapabilityError::PermissionDenied);
        assert_eq!(start.drop_bounding_capability(64, true), Err(CapabilityError::Invalid));
    }
}
