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
}
