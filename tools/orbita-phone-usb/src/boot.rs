//! The only action beyond Android SDK diagnostics. No flashing or unlock path.
use crate::{
    Error, Result,
    discover::{
        Device, one_fastboot,
        probe::{self, Facts},
    },
    profile::{Package, fingerprint},
    report::blockers,
    transport::{Request, Sdk, Transport},
};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, IsTerminal, Read, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const CANCEL: Error = Error("Запуск отменён. Команда загрузки не отправлена.");
const CHANGED: Error = Error("Телефон или его состояние изменились. Проверьте устройство заново.");
const STAGE: Error = Error("Не удалось подготовить проверенную временную копию на компьютере.");

struct Staged {
    folder: PathBuf,
    file: PathBuf,
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(&self.folder);
    }
}

impl Staged {
    fn write(package: &Package) -> Result<Self> {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| STAGE)?
            .as_nanos();
        let root = env::temp_dir().canonicalize().map_err(|_| STAGE)?;
        let folder = root.join(format!("orbita-phone-{}-{time}", std::process::id()));
        let mut builder = fs::DirBuilder::new();
        builder.recursive(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&folder).map_err(|_| STAGE)?;
        let tmp = Self {
            file: folder.join("boot.img"),
            folder,
        };
        let mut file = File::create_new(&tmp.file).map_err(|_| STAGE)?;
        file.write_all(package.bytes())
            .and_then(|_| file.sync_all())
            .map_err(|_| STAGE)?;
        Ok(tmp)
    }

    fn check(&self, package: &Package) -> Result<File> {
        let meta = fs::symlink_metadata(&self.file).map_err(|_| STAGE)?;
        if !meta.is_file() || meta.len() != package.bytes().len() as u64 {
            return Err(STAGE);
        }
        let mut open = OpenOptions::new();
        open.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            open.share_mode(1); // FILE_SHARE_READ only, until fastboot exits.
        }
        let mut file = open.open(&self.file).map_err(|_| STAGE)?;
        let mut bytes = Vec::with_capacity(package.bytes().len());
        (&mut file)
            .take(meta.len() + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| STAGE)?;
        if bytes != package.bytes() {
            return Err(STAGE);
        }
        Ok(file)
    }
}

fn inspect(sdk: &impl Transport, package: &Package) -> Result<(Device, Facts)> {
    let dev = one_fastboot(sdk)?;
    let facts = probe::read(sdk, &dev)?;
    if !blockers(&facts, Some(package)).is_empty() {
        return Err(CHANGED);
    }
    Ok((dev, facts))
}

fn run(sdk: &impl Transport, package: &Package, consent: impl FnOnce(&str) -> bool) -> Result<()> {
    let before = inspect(sdk, package)?;
    let p = package.review();
    let challenge = format!("BOOT {} {}", p.product, &p.image_sha256[..16]);
    if !consent(&challenge) {
        return Err(CANCEL);
    }
    let tmp = Staged::write(package)?;
    if before != inspect(sdk, package)? {
        return Err(CHANGED);
    }
    let _hold = tmp.check(package)?;
    // The exact target and the staged bytes are already fixed. Never retry on failure.
    let r = sdk
        .query(Request::Boot(before.0.serial(), &tmp.file))
        .map_err(|_| {
            Error("Fastboot не подтвердил завершение. Проверьте телефон. Автоповтора нет.")
        })?;
    if !r.ok {
        return Err(Error(
            "Fastboot не принял команду boot. Проверьте телефон. Автоповтора нет.",
        ));
    }
    Ok(())
}

pub(crate) fn interactive(sdk: &Sdk, package: &Package) -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(CANCEL);
    }
    let p = package.review();
    println!("Временный запуск · {} · {} · {}", p.product, p.board, p.soc);
    println!("SHA-256 образа   {}", fingerprint(package.bytes()));
    println!("SHA-256 ключа    {}", p.publisher_sha256);
    println!("Проверьте издателя независимо. Его подпись не гарантирует безопасность кода.");
    println!(
        "Fastboot boot передаст образ в RAM. Загруженное ядро сможет управлять телефоном, включая накопитель. Сохраните резервную копию."
    );
    run(sdk, package, |challenge| {
        println!(
            "Не отключайте кабель. Для запуска введите точно «{challenge}» или Enter для отмены."
        );
        if io::stdout().flush().is_err() {
            return false;
        }
        let mut text = String::new();
        io::stdin().lock().take(256).read_line(&mut text).is_ok()
            && text.ends_with('\n')
            && text.trim_end_matches(['\r', '\n']) == challenge
    })?;
    println!("Fastboot подтвердил команду boot. Запуск ядра на телефоне проверьте отдельно.");
    Ok(())
}

#[cfg(test)]
mod tests;
