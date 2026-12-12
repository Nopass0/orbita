//! Packed, NUL-terminated process arguments and environment for native guests.
use alloc::vec::Vec;

/// Immutable launch data for a single native address space.
pub struct Startup {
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
        fn append(out: &mut Vec<u8>, text: &str, separator: u8) -> Result<(), &'static str> {
            if text.as_bytes().contains(&0) || text.len() >= 32768 - out.len() {
                return Err("invalid or oversized process launch data");
            }
            out.extend_from_slice(text.as_bytes());
            out.push(separator);
            Ok(())
        }
        let mut arguments = Vec::new();
        append(&mut arguments, name, 0)?;
        for arg in args { append(&mut arguments, arg, 0)?; }
        let mut environment = Vec::new();
        for (key, value) in vars {
            if key.is_empty() || key.contains('=') { return Err("invalid environment name"); }
            append(&mut environment, key, b'=')?;
            append(&mut environment, value, 0)?;
        }
        Ok(Self { arguments, environment })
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
        if environment.last() != Some(&0) {
            return Err("unterminated environment");
        }
        for entry in environment.split(|byte| *byte == 0) {
            if entry.is_empty() {
                continue;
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
    fn packed_environment_is_inherited_and_validated() {
        let inherited = Startup::with_packed_environment("child", ["a"], b"PWD=/\0X=y\0").unwrap();
        assert_eq!(inherited.arguments, b"child\0a\0");
        assert_eq!(inherited.environment, b"PWD=/\0X=y\0");
        assert!(Startup::with_packed_environment("child", [], b"").unwrap().environment.is_empty());
        assert!(Startup::with_packed_environment("child", [], b"PWD=/").is_err());
        assert!(Startup::with_packed_environment("child", [], b"=bad\0").is_err());
        assert!(Startup::with_packed_environment("child", [], b"name\0").is_err());
    }
}
