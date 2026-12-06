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

### Эксперимент: приостановка одного процесса

`cargo +nightly kernel --locked --features resume-probe` добавляет
диагностику UEFI x86-64. При обычной сборке она выключена. Только
загрузочная фикстура включает пробу: пользовательский код возвращает
управление ядру, после чего тот же код продолжает исполнение в своём
неизменном адресном пространстве. В QEMU проверяются стек, флаг переноса,
выбранные общие и XMM-регистры и обычное завершение.

Метки прогона — `ring3: cooperative probe returned to kernel between slices`
и `ring3: cooperative probe state ok=true`. Сразу после них обычные CLI
пакеты продолжают запускаться. В обычной сборке этих меток быть не должно.
Это не готовое SDK-окно, не вытесняющий планировщик, не переключение между
двумя процессами и не поддержка AVX. Буфер поверхности подключён только
к тестовой GOP-композиции ниже, не к обычным приложениям.

### Тестовая передача картинки в GOP

Отдельный Rust-пакет `surface-pilot.orbpkg` перед завершением в ring 3
отправляет палитровую картинку 12×8 через существующий stdout SDK.
Только ядро с `resume-probe` принимает этот загрузочный сценарий: копирует
пиксели в ограниченный буфер, выводит фрагмент 96×64, затем освобождает
буфер и восстанавливает рабочий стол. Пакета нет в обычном образе.
Нового системного вызова, вывода произвольных приложений, окна или
Vulkan здесь нет. Проверяется вывод **после завершения** фикстуры,
а не программный интерфейс для работающих приложений.

Настоящий кадр QEMU/TCG (qemu64, 4 vCPU, 512 МиБ, 1920×1080, Software/GOP, фрагмент без масштабирования):

![Цветной фрагмент тестового пакета поверх рабочего стола](media/qemu-sdk-surface-fixture.webp)

Проверка пикселей и сквозного сценария Проводника, редактора и терминала:

```bash
cargo +nightly kernel --locked --features resume-probe
cargo +nightly run --release --locked -p orbita-build -- pack-all --surface-smoke
cargo +nightly build --release --locked -p orbita-build --example gui_workflow_disk
mkdir -p target/surface-esp/EFI/BOOT
cp target/x86_64-orbita-uefi/release/orbita-kernel.efi target/surface-esp/EFI/BOOT/BOOTX64.EFI
ORBITA_GUI_SURFACE_FIXTURE=1 bash scripts/qemu-workspace.sh \
  target/surface-esp target/orbita-surface-smoke-pkg.img \
  /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_VARS_4M.fd target/surface-workflow
```

### Показ кадра до завершения пакета

В отдельной сборке `surface-live-probe` одна доверенная фикстура отдаёт
управление после передачи пикселей, но до завершения `main`. Ядро
показывает фрагмент в цикле GOP, затем продолжает ту же функцию в прежнем
отображении памяти и освобождает фрагмент. Принимается только ELF,
побайтово совпадающий с образцом, заданным при сборке. Пока фикстура
приостановлена, оболочка не принимает пользовательский ввод, чтобы не
запустить другой процесс в общей области. Этот режим требует загрузки
без старта дополнительных ядер, не включается в обычном или Live USB
образе и не добавляет публичный оконный API, Vulkan или переключение
между процессами. В этом пилоте передача кадра не проходит через stdout:
тестовая операция копирует ровно 96 байт индексов в один слот текущего
запуска. После принятия повторы отклоняются; при выходе из участка
исполнения слот закрывается. Приложение не выбирает владельца и не
передаёт сохраняемых указателей. Старый отдельный тест кадра после
выхода по-прежнему использует свой текстовый диагностический путь.

```bash
cargo +nightly run --release --locked -p orbita-build -- pack-all --surface-smoke
export ORBITA_SURFACE_FIXTURE_ELF="$PWD/tests/ports/rust/surface-pilot/target/x86_64-unknown-none/release/surface-pilot"
cargo +nightly kernel --locked --features surface-live-probe
cargo +nightly build --release --locked -p orbita-build --example gui_workflow_disk
mkdir -p target/surface-live-esp/EFI/BOOT
cp target/x86_64-orbita-uefi/release/orbita-kernel.efi target/surface-live-esp/EFI/BOOT/BOOTX64.EFI
QEMU_CPUS=1 ORBITA_GUI_SURFACE_LIVE=1 bash scripts/qemu-workspace.sh \
  target/surface-live-esp target/orbita-surface-smoke-pkg.img \
  /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_VARS_4M.fd target/surface-live-workflow
```

Сценарий требует кадр до выхода, отметку о продолжении и завершении
с кодом 41, а затем отсутствие всех пикселей фикстуры после очистки.
Кадр снят через QMP до продолжения программы: QEMU qemu64/1 vCPU,
512 МиБ, Software/GOP, 1920×1080, показан фрагмент без масштабирования.

![Фрагмент GOP, пока тестовое приложение приостановлено](media/qemu-sdk-surface-live.webp)

Контроль на QEMU с одним vCPU: слева все 6144 пикселя тестового кадра
до возврата в приложение; справа та же область после завершения с
кодом 41 и очистки. Кадры сняты QMP; отсутствие фикстуры на втором
кадре проверяется побайтно по её палитре.

![GOP до продолжения приложения и после очистки](media/qemu-sdk-surface-reclaim.webp)

Черновой хостовый контракт текста держит не более 32 уже
декодированных символов. Текст может забрать только текущая пара
«поколение процесса + окно». Смена фокуса и закрытие очищают очередь,
а переполнение оставляет уже принятый текст. Это тестируемая часть
хранилища. Доверенный обработчик принимает уже упорядоченные решения
о фокусе и готовые символы, а не пакет клавиш со снимком фокуса на
конец кадра. Если порядок текста относительно смены фокуса неизвестен,
текст этого кадра отклоняется даже при возврате фокуса в прежнее окно.
Переполнение или управляющий символ в таком пакете не доставляют его
частично. Текст до переключения окна не попадает в новое окно;
системные сочетания нужно отфильтровать до передачи. Пока нет маршрута
от клавиатуры гостя, публичного syscall или поддержки двух одновременно
работающих приложений.

## Хост-инструмент (`orbita-build`)

- `orbita-build new <name>` — скаффолд приложения (или `dm alias appnew`);
- `orbita-build pack <dir>` / `pack-all` — сборка+упаковка+FAT-образ
  (`dm alias pkgbuild`);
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

Текстовый транспорт пока проверяется отдельно на хосте:
`try_deliver_focused_text_utf8` подготавливает целые символы UTF-8 в
буфере ядра, передаёт их проверенному получателю и удаляет из очереди
только после успешного приёма. Отказ сохраняет порядок для повторной
попытки. Смена активной поверхности по-прежнему очищает очередь; чужой
дескриптор, устаревшее поколение и слишком короткий буфер не вызывают
получателя. Помощник не читает и не проверяет пользовательские указатели
и не подключён к клавиатурному вводу этого тестового пакета.

Для отложенного результата доверенный композитор может запомнить
`focused_text_target()` до начала работы и затем передать его в
`route_prepared_text`. Любая смена фактического фокуса отменяет
старый результат, даже если то же окно снова активно. Закрытие
владельца тоже отменяет результат. Повторное подтверждение того
же фокуса не сбрасывает ввод. Это проверяется на хосте; реальный
маршрут клавиатуры, порядок завершения отложенной работы и гостевой
вызов ещё не подключены.


Если доверенный композитор знает точное место многосимвольного
результата в последовательности ввода, он может передать его в
`route_input(TrustedSurfaceInput::CommittedBatch(text))`. Вся строка
поступает в фокусированное окно целиком, в исходном порядке; переполнение
или управляющий символ отклоняет весь набор. Непозиционированный
текст кадра по-прежнему проходит отдельно. Этот контракт проверен
только на хосте; он не включает раскладку, IME или API гостевого ввода.
