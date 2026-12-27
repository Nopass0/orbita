//! The shell selects data only. The kernel selects the immutable V8 worker
//! pinned at boot. Scripts cannot change which program serves the browser.
use super::{Arc, CommandResult, MemoryVolume, ShellEnvironment, ShellHost, String, Vec, format};
use sha2::{Digest, Sha256};

const SCRIPT_LIMIT: usize = 512 << 10;
const LIBRARY_LIMIT: usize = 320 << 10;
const LIBRARIES: &str = "/home/user/ports/node-libs";
const USAGE: &str = "js [--node-libs] (-e EXPRESSION | FILE.js | -)";

fn library(fs: &MemoryVolume) -> Option<Arc<Vec<u8>>> {
    let literal = |path: &str| {
        fs.metadata_literal_file(path).ok()?;
        fs.file_version(path).ok()
    };
    let active = literal(&format!("{LIBRARIES}/active.txt"))?;
    if active.len() != 64 || !active.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let key = core::str::from_utf8(&active).ok()?;
    let code = literal(&format!("{LIBRARIES}/{key}.js"))?;
    if code.is_empty()
        || code.len() > LIBRARY_LIMIT
        || core::str::from_utf8(&code).is_err()
        || format!("{:x}", Sha256::digest(&*code)) != key
    {
        return None;
    }
    Some(code)
}

fn packet(library: &[u8], code: &[u8]) -> Result<Arc<Vec<u8>>, &'static str> {
    if code.len() > SCRIPT_LIMIT || library.len() > LIBRARY_LIMIT {
        return Err("js: input limit exceeded");
    }
    if core::str::from_utf8(code).is_err() {
        return Err("js: expected UTF-8 input");
    }
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(4 + library.len() + code.len())
        .map_err(|_| "js: out of memory")?;
    buffer.extend_from_slice(&(library.len() as u32).to_le_bytes());
    buffer.extend_from_slice(library);
    buffer.extend_from_slice(code);
    Ok(Arc::new(buffer))
}

pub(super) fn run(
    env: &ShellEnvironment,
    fs: &MemoryVolume,
    host: &mut dyn ShellHost,
    args: &[String],
    stdin: Option<Arc<Vec<u8>>>,
) -> CommandResult {
    let (libs, rest) = match args {
        [flag, rest @ ..] if flag == "--node-libs" => {
            let Some(libs) = library(fs) else {
                return CommandResult::err("js: missing or invalid node-libs bundle", None);
            };
            (Some(libs), rest)
        }
        _ => (None, args),
    };
    let file;
    let (expression, code) = match (rest, stdin.as_deref()) {
        ([option, expression], _) if option == "-e" => (true, expression.as_bytes()),
        ([], Some(data)) => (false, data.as_slice()),
        ([dash], Some(data)) if dash == "-" => (false, data.as_slice()),
        ([dash], None) if dash == "-" => {
            return CommandResult::err("js: expected standard input", None);
        }
        ([path], _) if !path.starts_with('-') => {
            let Ok(bytes) = fs.file_version(&super::resolve_path(env.cwd(), path)) else {
                return CommandResult::err("js: cannot read script", None);
            };
            file = bytes;
            (false, file.as_slice())
        }
        _ => return CommandResult::err(USAGE, None),
    };
    let libs = libs.as_deref().map_or(&[][..], Vec::as_slice);
    match packet(libs, code) {
        Ok(input) => super::transport::streams("js", host.exec_javascript(expression, input)),
        Err(why) => CommandResult::err(why, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn bounded_packet_separates_library_source_and_utf8_without_quoting() {
        let data = packet(b"test", "print('мир')".as_bytes()).unwrap();
        assert_eq!(&data[0..4], &4u32.to_le_bytes());
        assert_eq!(&data[4..8], b"test");
        assert_eq!(&data[8..], "print('мир')".as_bytes());
        assert!(packet(&[], &[0xff]).is_err());
        assert!(packet(&[], &vec![0; SCRIPT_LIMIT + 1]).is_err());
        assert!(packet(&vec![0; LIBRARY_LIMIT + 1], b"").is_err());
        assert_eq!(&packet(&[], &[]).unwrap()[..], &[0; 4]);
    }
}
