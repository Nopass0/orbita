//! Desktop builder. Never opens an existing output path, including disks.
use orbita_fs::diskfs::SectorDevice;
use orbita_setup::{Volume, media::Kit, payload::MAX_IMAGE};
use std::{
    env,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    process::ExitCode,
};

struct Image(File);
impl SectorDevice for Image {
    fn read_sector(&mut self, at: u32, out: &mut [u8; 512]) -> bool {
        self.read_sectors(at, out)
    }
    fn write_sector(&mut self, at: u32, bytes: &[u8; 512]) -> bool {
        self.write_sectors(at, bytes)
    }
    fn read_sectors(&mut self, at: u32, out: &mut [u8]) -> bool {
        self.0.seek(SeekFrom::Start(u64::from(at) * 512)).is_ok() && self.0.read_exact(out).is_ok()
    }
    fn write_sectors(&mut self, at: u32, bytes: &[u8]) -> bool {
        self.0.seek(SeekFrom::Start(u64::from(at) * 512)).is_ok() && self.0.write_all(bytes).is_ok()
    }
}
impl Volume for Image {
    fn flush(&mut self) -> bool {
        self.0.sync_all().is_ok()
    }
}

fn input(path: &Path) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_IMAGE as u64 {
        return Err(format!("invalid EFI input {}", path.display()));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(1 + MAX_IMAGE as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != meta.len() {
        return Err(format!("input changed: {}", path.display()));
    }
    Ok(bytes)
}
fn make(loader: &Path, demo: &Path, system: &Path, output: &Path) -> Result<(), String> {
    if output.extension().and_then(|x| x.to_str()) != Some("img") {
        return Err("output must be a new .img file".into());
    }
    let loader = input(loader)?;
    let demo = input(demo)?;
    let system = input(system)?;
    let mut id = [0u8; 16];
    getrandom::fill(&mut id).map_err(|e| e.to_string())?;
    id[7] = (id[7] & 15) | 64;
    id[8] = (id[8] & 63) | 128;
    let kit =
        Kit::new(id, &loader, &demo, &system).map_err(|e| format!("invalid setup kit: {e:?}"))?;
    let file = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(output)
        .map_err(|e| format!("new image {}: {e}", output.display()))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("expected a new regular file".into());
    }
    file.set_len(kit.bytes()).map_err(|e| e.to_string())?;
    kit.write_image(&mut Image(file))
        .map_err(|e| format!("incomplete image, do not boot: {e:?}"))?;
    println!("Verified {} ({} bytes)", output.display(), kit.bytes());
    Ok(())
}
pub(super) fn run() -> ExitCode {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let result = match args.as_slice() {
        [command, loader, demo, system, out] if command == "image" => make(
            loader.as_ref(),
            demo.as_ref(),
            system.as_ref(),
            out.as_ref(),
        ),
        _ => Err("usage: orbita-setup image BOOTX64.EFI DEMO.EFI SYSTEM.EFI NEW.img".into()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
