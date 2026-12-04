# Нативные приложения с Rust std

`pack-std` собирает upstream-библиотеку `std` из компонента `rust-src`,
компилирует Cargo-проект для `x86_64-unknown-orbita` и упаковывает статический
ELF в ORBEXEC. У приложения обычная точка входа `fn main()`. Обычные
зависимости Cargo могут использовать `std` без импорта `orbita-sdk`.
Сборка проходит на хосте, полученное приложение исполняется ядром Orbita в ring 3.

## Воспроизведение

Нужны Git, Python 3, x86-64 ELF-компилятор C и согласованные версии rustc и
rust-src. Порт привязан к коммиту Rust `064405c5f`. Windows использует
Clang с целью ELF. Переменная `ORBITA_CC` позволяет указать путь к компилятору.
`PYTHON` задаёт исполняемый файл Python. Из корня репозитория:

```sh
rustup toolchain install nightly-2026-12-03 --component rust-src
cargo +nightly-2026-12-03 run --locked --release -p orbita-build -- pack-std tests/ports/rust-std std-demo
```

Последний аргумент — имя бинарной цели из Cargo.toml. Для своего проекта
предварительно создайте Cargo.lock. Результат примера — `target/orbita-pkg/std-demo.orbpkg`.
При доставке пакета в гостевой каталог `/pkg` используйте `pkg install std-demo`
и `run std-demo`. Существующие приложения с `#![no_std]` собираются командой `pack`.

Для отдельного загрузочного теста команда `pack-all --std-smoke` создаёт
`target/orbita-std-smoke-pkg.img`. Подключите его как диск доставки в обычной
конфигурации QEMU. Проверка лога:

```sh
python3 scripts/check-upstream-std.py serial.log
```

## Что работает

| Возможность | Контракт платформы |
|---|---|
| Память | System использует одну C-кучу размером 256 КиБ с выравниванием и повторным использованием блоков. Лимит ELF до начала кучи — 512 КиБ. |
| Коллекции и зависимости | Vec, String, HashMap и serde_json проверены в госте. Для ключей HashMap используется upstream fallback однониточных платформ. Криптографический источник энтропии отсутствует. |
| Консоль | println! и eprintln! направляют UTF-8 в существующий текстовый вывод приложения. stdin получает EOF. |
| Файлы | fs::write атомарно заменяет содержимое файла в RAM VFS. File::open и Read используют дескриптор гостя, освобождаемый через Drop. Проверены read_exact, read_to_end, read_to_string, EOF и NotFound. Доступ по абсолютным путям. |
| Время | Instant читает миллисекунды загрузочного таймера Orbita. Разрешение зависит от работы таймера. |
| Исполнение | Один поток на процесс. Возврат из main и std::process::exit завершают приложение через Orbita ABI. |

Перенос касается платформенного слоя. Копия rust-src с патчем находится в
`target/orbita-std/`. Глобальный sysroot rustup остаётся доступен другим целям.
Используется механизм `-Zbuild-std` и переключатель корня исходников конкретной
версии Cargo. Для обновления Rust нужно проверить патч, ABI и тест запуска.
Операции без адаптера могут возвращать Unsupported или вызывать стандартную
панику платформы, в том числе SystemTime::now. Потоки ОС, дочерние процессы,
полная libc/POSIX и rustc/Cargo внутри гостя остаются в работе. Для запуска
самого rustc гостю потребуются существенно большее адресное пространство,
программные файлы компилятора, линкер и поддержка его системных операций.

```mermaid
flowchart LR
    App[Обычный Cargo-проект] --> Build[pack-std]
    Rust[rust-src и Orbita PAL] --> Build
    C[CRT и libc Orbita] --> Build
    Build --> Package[ELF в ORBEXEC]
    Package --> Guest[Orbita ring 3]
    Guest --> VFS[Дескрипторы и VFS]
```
