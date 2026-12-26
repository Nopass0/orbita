# ABI, приложения и пакеты

Как Rust-приложение собирается на хосте, доставляется в ОС и исполняется
нативно.

## Жизненный цикл приложения

Схема ниже показывает исторический нативный вызов через ABI-таблицу.
В текущем QEMU smoke дополнительно проверяется отдельный путь ring 3
(оба автозапуска и пережитый ядром сбой процесса).

```mermaid
sequenceDiagram
    participant Dev as Разработчик (хост)
    participant OB as orbita-build
    participant Q as QEMU (диск pkg)
    participant K as Ядро Orbita
    participant App as Приложение (ring0 v1)

    Dev->>OB: dm alias pkgbuild
    OB->>OB: cargo x86_64-unknown-none (rust-lld, base 0x10000000)
    OB->>OB: Сегменты линкера → ORBIMG → ORBEXEC (.orbpkg)
    OB->>OB: FAT16-образ (fat_writer)
    OB->>Q: target/orbita-pkg.img
    Note over K: boot: ahci-storage порт 1 → FAT mount → /pkg staged
    K->>K: pkg install hello (/apps) или autorun (auto=1)
    K->>K: Проверка ORBIMG, копирование и обнуление BSS
    K->>App: orb_main(&ABI_TABLE) — Win64↔SysV мост
    App->>K: ABI-вызовы (stdout/fs/mem/time/os/net)
    App-->>K: report_exit(code)
    K-->>Dev: [app]-строки в serial, exit=N, ОС продолжает работу
```

## Формат нативного приложения x86-64

Внешний контейнер `ORBEXEC` хранит манифест. Для запуска ядро принимает
только [образ Orbita версии 1](../crates/orbita-abi/src/image.rs).
Загрузка в фоне, запуск ребёнка и замена процесса проверяют один формат.
Встроенный `cc` записывает его прямо из машинного кода через
`orbita_sdk::package::machine_code`. Системный упаковщик извлекает
из промежуточного файла линкера только данные загружаемых участков.
Секции отладки, выравнивание файла и таблицы линкера в образ не входят.

| Смещение | Поле |
|---|---|
| 0–7 | Шесть байт `ORBIMG`, версия 1, архитектура 1 (x86-64) |
| 8–11 | Смещение точки входа от `0x10000000` |
| 12–15 | Число областей, от 1 до 32 |
| 16 и далее | На область четыре числа u32 LE — смещение от базы, длина данных, длина в памяти и права (4 R, 5 RX, 6 RW) |
| После таблицы | Ровно указанные данные областей подряд, в порядке возрастания адресов |

Остаток области в памяти заполняется нулями. Куча std может быть
только последней, с разрешённым адресом и размером. В обычном SDK
граница образа остаётся 512 КиБ. Вход допускается только в загруженные
исполняемые байты. Пересечение участков, усечение и хвостовые данные
отклоняются до изменения предыдущего процесса. Флаги описывают проверенный
макет. Защита каждой страницы от исполнения зависит от настроек MMU.

Обновляйте ядро и пакеты вместе. Предпочтительна пересборка из исходников.
Для ранее выпущенного непривилегированного пакета Orbita со стандартной
разметкой можно создать отдельную копию. Существующий файл назначения
не перезаписывается. Конвертация сохраняет манифест, включая автозапуск,
поэтому используйте доверенные пакеты.

```sh
cargo run --release --locked -p orbita-build -- repack old.orbpkg new.orbpkg
cargo run --release --locked -p orbita-build -- verify new.orbpkg
```

Эта команда предназначена для программ с ABI Orbita. Готовые программы
других систем требуют поддержки их исходного формата и соглашений о
[системных вызовах](native-compatibility.md).

## Слой ABI

```mermaid
flowchart LR
    subgraph App[Приложение · x86_64-unknown-none · SysV]
        SDK[orbita-sdk<br/>entry! / println! / sys::*]
        ALLOC[global_allocator]
    end
    subgraph Kernel[Ядро · x86_64-unknown-uefi · Win64]
        T[ABI_TABLE · orbita-abi · sysv64]
        IMPL[реализации: fs→MemoryVolume, mem→heap,<br/>stdout→терминал+serial, …]
    end
    SDK -- "косвенный вызов через таблицу" --> T
    ALLOC --> T
    T --> IMPL
    note1["Legacy ABI: приложение<br/>не линкуется с ядром"] -.-> T
```


## Поток данных

```
apps/<name>/src/main.rs
  │ orbita-sdk: entry! { fn main() -> i32 { … } }
  ▼  dm alias pkgbuild  (orbita-build)
cargo rustc --target x86_64-unknown-none
  (rust-lld, линкер-скрипт: база 0x1000_0000, ENTRY(orb_main), static)
  ▼
ELF64 (ET_EXEC, va==pa)
  ▼  проверка, удаление служебных данных линкера, запись ORBIMG
hello.orbpkg  = ORBEXEC-контейнер (манифест name/entry/base/auto + ORBIMG)
  ▼  orbita-fs::fat_writer
target/orbita-pkg.img  (FAT16, файлы в /pkg; свой писатель = свой читатель)
  ▼  QEMU: -device ide-hd,bus=orbita_ahci.1  (порт 1 AHCI)
ядро: ahci-storage драйвер → FatVolume::mount → копия /pkg в RAM-том
  ▼  в ОС
pkg install hello → /apps/hello.orbexec   (или авто: auto=1 в манифесте)
run hello → загрузка ORBIMG → orb_main(&ABI_TABLE)
  ▼
[app] строки в терминал+serial → report_exit(code) → exit=N
```

## ABI (`orbita-abi`)

Версионированная C-ABI таблица, все записи `extern "sysv64"`:

| Поле | Назначение |
|---|---|
| `stdout_write` | строка вывода приложения |
| `fs_read` / `fs_write` / `fs_list` / `fs_delete` | файлы на живом томе |
| `mem_alloc` / `mem_free` | куча приложения (через kernel heap) |
| `time_ms` | монотонное время |
| `os_info` | сводка ОС (версия, рендерер, CPU, куча) |
| `net_interfaces` | сетевые интерфейсы |
| `report_exit` | код возврата (надёжнее rax между ABI) |

Для native-приложений `FS_READ_SIGNED` и `FS_LIST_SIGNED` возвращают число
байт ≥ 0 (включая пустой результат), а ошибку кодируют отрицательным
`AbiStatus`. Нулевой указатель и нулевая ёмкость запрашивают нужный размер.
`FS_SIGNED_CAPS` должен вернуть точный маркер `FS_SIGNED_V1` перед
использованием этих операций. SDK проверяет это автоматически и возвращает
`FsError::Unsupported` на старом ядре. Старые номера `FS_READ` и `FS_LIST`
сохраняют прежнее поведение для уже собранных пакетов; их положительные
коды ошибок неотличимы от некоторых длин, поэтому SDK на них не откатывается.
Для фиксированного буфера используйте `sys::fs::read_into`: если файл больше
буфера, функция не записывает частичный результат.

Приложение не линкуется с ядром: только косвенные вызовы через таблицу —
это прямой ABI-путь. Отдельный путь ring 3 использует системные вызовы.

## SDK (`orbita-sdk`)

```rust
#![no_std]
#![no_main]
use orbita_sdk::{println, sys::fs};

orbita_sdk::entry! {
    fn main() -> i32 {
        println!("hello from Orbita");
        if fs::write("/home/note", b"hello").is_err() {
            return 1;
        }
        0
    }
}
```

Глобальный аллокатор приложения (`String`/`Vec`) ходит через
`mem_alloc`/`mem_free` таблицы.

### Случайные данные для приложений

[`orbita_sdk::sys::random::fill`](../crates/orbita-sdk/src/sys/random.rs)
получает данные от того же генератора ядра, что и HTTPS. Для больших
буферов SDK делает несколько запросов по 256 байт. Используйте буфер
только после успешного завершения всего вызова. При ошибке одна или
несколько первых частей уже могут быть записаны.

```rust
fn session_token() -> Result<[u8; 32], orbita_sdk::sys::random::Error> {
    let mut token = [0; 32];
    orbita_sdk::sys::random::fill(&mut token)?;
    Ok(token)
}
```

Если приложение использует `getrandom` 0.4 прямо или через зависимости,
добавьте `getrandom = "0.4"` в его `Cargo.toml` и вызовите макрос один
раз в основном файле программы. В проекте уже выбрана настройка
`getrandom_backend="custom"` для цели `x86_64-unknown-orbita`.

```rust
#[cfg(target_os = "orbita")]
orbita_sdk::register_getrandom!();
```

[`RANDOM_FILL`](../crates/orbita-abi/src/lib.rs) добавлен под номером
185. Версия таблицы, номера предыдущих вызовов и размер блока запроса
остались прежними. Аргументы `a1` и `a2` задают адрес и длину выходного
буфера от 1 до 256 байт, `a3` содержит `RANDOM_FILL_V1`, `a4` равен нулю.
Только ответ `RANDOM_FILL_V1` подтверждает запись всех байтов. На старом
ядре новый клиент получает ошибку. Ранее собранные пакеты сохраняют
исходный выбор источника. Для перехода на генератор ядра их нужно
пересобрать.

```mermaid
flowchart LR
    App[Приложение] --> SDK[SDK или getrandom]
    SDK --> Check{Версия и буфер допустимы}
    Check -->|Да| Kernel{Генератор ядра готов}
    Kernel -->|Да| Copy[Запись до 256 байт и подтверждение]
    Copy --> SDK
    Kernel -->|Нет| Fail[Ошибка приложения]
    Check -->|Нет| Fail
```

## Сторонние исполняемые файлы

[Консольные программы x86-64](compat.md#прямой-запуск-из-терминала) получают
отдельный стек и соглашение о системных вызовах. Вход `SYSCALL` сначала
проверяет владельца текущего контекста. Номер из Linux или Windows
не может стать запросом SDK Orbita. Входной файл не получает флаги
автозапуска и привилегии из манифеста пакета.

Для [проверки многопоточной программы](compat.md#codex-cli-из-выпуска-linux)
можно использовать Codex CLI из официального выпуска Linux.

## Исполнение: старый прямой путь и ring 3

В headless QEMU проверяются `autorun3 hello exit=0 ring3`,
`autorun3 sysinfo exit=0 ring3` и `fault-kill ok=true`. Это не значит,
что весь интерфейс Orbita SDK доступен в ring 3 и что работают готовые
Linux/Windows программы. Ниже — ограничения прямого legacy-вызова.

- ring0, identity-mapped; образ загружается в зарезервированный на старте
  регион `0x1000_0000` (1 MiB), стек — отдельные 256 KiB из kernel heap;
- ядро (Win64-таргет) ↔ приложение (SysV-таргет): naked-трамплин
  переключает стек и сохраняет rdi/rsi (см. `kernel/src/abi.rs`,
  `call_with_stack`);
- паника приложения печатает сообщение и останавливает систему
  (это ограничение legacy-пути, не проверенного ring 3);
- `ORBITA_QEMU_EXTRA` и headless-проверка: `autorun`-приложения
  (`auto=1` в манифесте) ставятся и запускаются при каждом буте.

## Хост-инструмент (`orbita-build`)

- `orbita-build new <name>` — скаффолд приложения (или `dm alias appnew`);
- `orbita-build new-ui <name>` — скаффолд приложения с нативным окном рабочего
  стола из `sdk/ui-template` (см. [нативные окна](native-desktop-views.md));
- `orbita-build pack <dir>` / `pack-all` — сборка+упаковка+FAT-образ
  (`dm alias pkgbuild`); `pack-all --ui-smoke` добавляет `orbit-note`;
- маркер `auto = true` в `[package.metadata.orbita]` включает автозапуск.

## Форматы

- **ORBEXEC** (`orbita-process/src/format.rs`): magic `ORBEXEC\0`,
  version, flags(root), api-version, manifest_len, payload_len,
  `key=value`-манифест, образ ORBIMG для машинного кода.
- **.orbpkg** — тот же ORBEXEC-контейнер, имя файла = имя пакета.
- **FAT-доставка** — FAT16-образ, файлы в `/pkg`; читатель в ОС —
  `orbita-fs::fat` (FAT12/16/32, LFN, read-only).

Для следующих языков и пакетов см. [матрицу портирования](porting-matrix.md).


## Проверки на границе API

Текстовые параметры системных вызовов должны содержать корректный UTF-8
и находиться в допустимом диапазоне вызывающего процесса. Двоичные
буферы не преобразуются в текст. Приложение получает статус ошибки,
если проверка входа не пройдена. Проверки диапазонов выполняются на
хосте; обычные сценарии SDK (stdout, файлы, сеть и завершение)
проверяются в гостевой сборке. Это не заменяет проверку полной изоляции.
