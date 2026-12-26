//! Orbita Phone USB. Read-only inspection is separate from opt-in RAM boot.
#![forbid(unsafe_code)]

mod boot;
mod cli;
mod discover;
mod profile;
mod report;
mod transport;

use cli::{Args, Mode};
use profile::Package;
use std::{fmt, fs, io::Write, path::Path, process::ExitCode};
use transport::Sdk;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Error(&'static str);
type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

fn save(path: &Path, body: &[u8]) -> Result<()> {
    let mut file = fs::File::create_new(path).map_err(|_| {
        Error("Невозможно создать отчёт. Укажите новый путь без существующего файла.")
    })?;
    file.write_all(body)
        .and_then(|_| file.sync_all())
        .map_err(|_| Error("Не удалось записать отчёт полностью."))
}

fn diagnose(args: &Args, sdk: &impl transport::Transport, package: Option<&Package>) -> Result<()> {
    let report = report::collect(sdk, args.simulation.is_some(), package);
    report.print();
    if let Some(ref path) = args.json {
        let mut data =
            serde_json::to_vec_pretty(&report).map_err(|_| Error("Ошибка подготовки JSON."))?;
        data.push(b'\n');
        save(path, &data)?;
    }
    if let Some(ref path) = args.html {
        save(path, report.html().as_bytes())?;
    }
    if args.mode == Mode::Check && !report.compatible() {
        return Err(Error("Совместимость для загрузки не подтверждена."));
    }
    Ok(())
}

fn run() -> Result<()> {
    let Some(args) = cli::parse(std::env::args_os().skip(1))? else {
        println!("{}", cli::HELP);
        return Ok(());
    };
    if let Some(mock) = args.simulation {
        return diagnose(&args, &mock, None);
    }
    let package = args.input.as_ref().map(Package::load).transpose()?;
    match (args.mode, package.as_ref()) {
        (Mode::Verify, Some(p)) => {
            let r = p.review();
            println!(
                "Подпись и образ проверены · {} · {} · {} байт",
                r.product, r.board, r.image_bytes
            );
            println!("SHA-256 образа   {}", r.image_sha256);
            println!("SHA-256 ключа    {}", r.publisher_sha256);
            println!("Аппаратная совместимость отдельно проверяется через check.");
            Ok(())
        }
        (Mode::Boot, Some(p)) => boot::interactive(&Sdk::locate(args.tools)?, p),
        (Mode::Scan | Mode::Check, p) => diagnose(&args, &Sdk::locate(args.tools.clone())?, p),
        _ => Err(Error("Отсутствует подписанный комплект.")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Orbita Phone USB · {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod main_tests;
