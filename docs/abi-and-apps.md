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
    OB->>OB: ELF → ORBEXEC (.orbpkg)
    OB->>OB: FAT16-образ (fat_writer)
    OB->>Q: target/orbita-pkg.img
    Note over K: boot: ahci-storage порт 1 → FAT mount → /pkg staged
    K->>K: pkg install hello (/apps) или autorun (auto=1)
    K->>K: ELF-лоадер (PT_LOAD, bss-zero) + стек 256КБ
    K->>App: orb_main(&ABI_TABLE) — Win64↔SysV мост
    App->>K: ABI-вызовы (stdout/fs/mem/time/os/net)
    App-->>K: report_exit(code)
    K-->>Dev: [app]-строки в serial, exit=N, ОС продолжает работу
```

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
  ▼  оборачивание
hello.orbpkg  = ORBEXEC-контейнер (манифест name/entry/base/auto + ELF)
  ▼  orbita-fs::fat_writer
target/orbita-pkg.img  (FAT16, файлы в /pkg; свой писатель = свой читатель)
  ▼  QEMU: -device ide-hd,bus=orbita_ahci.1  (порт 1 AHCI)
ядро: ahci-storage драйвер → FatVolume::mount → копия /pkg в RAM-том
  ▼  в ОС
pkg install hello → /apps/hello.orbexec   (или авто: auto=1 в манифесте)
run hello → ELF-лоадер (PT_LOAD, bss-zero) → orb_main(&ABI_TABLE)
  ▼
[app] строки в терминал+serial → report_exit(code) → exit=N
```

### Сведения об установленном пакете

`pkg installed hello` читает запись, установленную вручную на постоянном
системном томе. Команда работает после перезагрузки без установочного
носителя и показывает имя, сохранённый `version`, размер ORBEXEC в байтах
и описание из манифеста, если оно есть. `version=unknown` означает, что
допустимого значения в сохранённом манифесте нет. Это версия, указанная
автором пакета, а не проверка подписи или совместимости.

`pkg info hello` по-прежнему описывает входящий пакет из `/pkg`. Новая
команда не берёт его вместо установленной записи, не читает временные
копии из `/apps` и не запускает программу. Ошибка хранилища или
повреждённая запись не выдаётся за отсутствие пакета. В RAM-only режиме
без постоянного тома команда сообщает, что хранилище недоступно.
Перед записью на постоянный том `pkg install` проверяет формат
и границы ELF тем же кодом, что и загрузчик. При явной установке
одноимённого пакета несовместимый формат отвергается до записи:
прежний файл остаётся установленным. Проверка заголовков не
запускает приложение и не гарантирует его поведение.

Автоматическое обновление, восстановление после отключения питания,
разрешение зависимостей и подписи остаются отдельными задачами
[#211](https://github.com/Nopass0/orbita/issues/211).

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
  `key=value`-манифест, payload (ELF).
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
