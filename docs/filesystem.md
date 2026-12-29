# Orbita filesystem API

The ordinary development kernel uses three storage modules.

```text
crates/orbita-hw/src/ahci.rs        transport: real SATA DMA driver
crates/orbita-fs/src/diskfs.rs      OrbitaFS: persistent block filesystem
crates/orbita-fs/src/memory.rs      MemoryVolume: RAM-backed volume
```

Any block device implements `SectorDevice` (`read_sector`/`write_sector`)
and OrbitaFS runs on top: AHCI for the ordinary development kernel,
a RAM array in host tests.

**Use disposable virtual disks for ordinary development boots.** On
mount failure the kernel tries to format the AHCI disk assigned to
OrbitaFS. This is not limited to an empty disk. The separate
[Live USB image](live-usb.md) disables internal storage. It runs without
installing Orbita on the computer.

## Live USB profiles

Live uses a `MemoryVolume` as its working tree. On a verified boot
stick, [Profile](../crates/orbita-fs/src/memory/profile.rs) serializes
the user tree, changes under `/apps` and desktop preferences.
[Store](../crates/orbita-fs/src/portable.rs) alternates between two
snapshots in the preallocated FAT32 file `ORBITA.DAT`. The kernel checks
the boot device, both FAT copies and the file's contiguous extent before
enabling writes. Live leaves internal disks unmounted.

Run `usb status` to check the mode. In `RAM only` mode, changes disappear
at shutdown. To confirm a save, run `usb sync` and wait for
`saved generation=N clean`. Before removing the stick, run `usb eject`
and wait for `ejected`. Further changes stay in RAM.

## On-disk layout (512-byte sectors)

```text
sector 0         superblock: magic "ORBFS1", version, geometry, checksum
sector 1..       free-space bitmap (1 bit per data block)
32–1024 sectors  inode table (128 B per inode, 4 per sector)
data_start..     data blocks: 8-byte next pointer + 504 B payload
```

Inodes carry a kind, parent slot, name, size and first block. Slot 0 is the
immutable root directory `/`. Each UTF-8 component can contain up to 255
bytes. The name field stores either the original short name or a descriptor.
Read names through `list_dir` to obtain the full text.

| UTF-8 length | Storage | Extra sectors |
|---|---|---|
| 1–56 | Original zero-padded field | 0 |
| 57–92 | Tagged descriptor, 40 bytes of text and up to 52 bytes in the inode tail | 0 |
| 93–255 | Same 92-byte prefix and the remaining bytes in an owned sector | 1 |

The descriptor starts with `ff 4f 52 42 2e 4e 31`, then one byte of length,
the CRC32 of the complete name and a little-endian overflow LBA or zero.
A continuation sector starts with `ORBNAM1\0`, its owner slot and parent.
All unused bytes are zero. The leading `ff` cannot start valid UTF-8.
Older kernels can still access ordinary names. They cannot open long names
and may show replacement characters when listing them. Use a current
kernel and disk utility on a volume with extended names.

```mermaid
flowchart LR
    A[Validate component] --> B{Over 92 bytes?}
    B -->|Yes| C[Write owner and name tail]
    B -->|No| D[Commit needed bitmap changes]
    C --> D
    D --> E[Publish inode]
    E --> F[Reclaim superseded data]
```

Mount validates length, owner, sector range, allocation, uniqueness of each
overflow sector, UTF-8, padding and CRC before indexing extended names.
Reading a file, replacing it or unlinking it cannot treat a continuation
sector as a data block. Replacing the contents keeps the existing name.
If the device reports an error during inode publication, the new sectors
stay reserved because the result of the write is uncertain. A filesystem
checker is needed to recover leaked allocations after such an error.
Manual package identifiers retain their original 48-byte bound.

## Public API (`OrbitaDiskFs`)

| Call | Meaning |
|---|---|
| `format(device, blocks)` | initialize the volume |
| `mount(device)` | open a formatted volume |
| `write_file(dev, path, data)` | write/replace; **parent dirs auto-created** |
| `read_file(dev, path)` | read into a byte vector |
| `delete_file(dev, path)` | delete file or **empty** directory |
| `create_dir(dev, path)` | create directory (mkdir -p) |
| `list_dir(path)` | entry names of a directory |
| `list()` | all file names |
| `file_count()` / `dir_count()` | inventory |
| `capacity_bytes()` / `free_bytes()` / `used_bytes()` | capacity API |
| `usage_percent_hundredths()` | usage, 0..10000 |

Paths are hierarchical (`/etc/net/wifi.cfg`), `/`-optional, resolved
component-wise from the root. Replacement rules: a file may not replace
a directory; directories delete only when empty; the root is immutable.

## Неизменяемый том ORBFS1

`diskfs::frozen::FrozenOrbitaFs` получает исключительное владение
`ReadPartition` до чтения суперблока. Драйвер должен гарантировать
защиту от записи и обнаруживать потерю идентичности. Объём диска и
имя файла сами по себе не подтверждают, что носитель не менялся.

```mermaid
sequenceDiagram
    participant D as Защищённый том
    participant M as FrozenOrbitaFs
    participant H as Рабочая область в памяти
    participant A as Приложение
    D->>M: Поколение, суперблок, таблица файлов, карта занятых блоков
    M->>H: Имена, права, длины и ссылки на источник
    A->>H: Первый диапазон
    H->>M: Проверка прав и версии
    M->>D: Проверка всей цепочки и последнего указателя
    M-->>H: Карта секторов и запрошенные байты
    H-->>A: Только проверенный диапазон
    A->>H: Повторный диапазон
    H->>D: Соседние секторы группами до 128
    D-->>A: Результат через сверку карты и поколения
```

Параметр `threshold` задаёт минимальную длину для отложенного чтения.
Пустые и более короткие файлы восстанавливаются сразу. Число сохранённых
записей в `MirrorReport` учитывает отложенные файлы до проверки их данных.
Длина цепочки проверяется по ссылкам,
доступности каждого блока, отсутствию повторов и точному завершению.
Для непрерывного участка от начала файла сохраняются номер первого
сектора и длина участка. Каждый переход всё равно проверяется, включая
последнюю ссылку. С первого разрыва цепочки адреса записываются явно
по четыре байта на 504 байта полезных данных. При чтении проверяется
и переход с последнего непрерывного сектора на первый отдельный.

Для непрерывного файла длиной 125 978 938 байт индекс описывает
249 959 секторов двумя полями по четыре байта без отдельного массива
на 999 836 байт. Это экономия на адресах. Число секторов, необходимых
для проверки целостности, от этого не меняется. Чтение целого
содержимого при явном запросе по-прежнему требует места под этот файл.

При замене файла в памяти старый дескриптор сохраняет исходную версию.
Потеря поколения запрещает доступ и к сохранённой версии через ранее
открытый источник. На исходный диск ничего не записывается. Пример
работы на фиксированном VirtIO-устройстве приведён в
[проверке ARM64](telegram-foss.md#защищённый-домашний-том-на-arm64).

## System tree (seeded on first format)

```text
/bin    system binaries (ORBEXEC, root) — orbita-init, orbita-shell
/lib    shared libraries (ORBLIB)        — liborbita-fs/net/ui
/boot   boot binaries + loader.cfg + boot counter
/etc    REAL configuration — orbita.conf: loaded from disk at boot,
        applied live (hostname), editable in the OS and persisted back
```

## Medium awareness

`StorageKind` (orbita-hw) classifies HDD (with RPM), SSD, removable,
NVMe, USB flash, RAM disks — from ATA IDENTIFY word 217 and the bus.
`AhciDisk::capacity_bytes()` reports raw disk capacity.

## Guarantees and tests

Host-side unit tests cover: format/mount roundtrip, unformatted
rejection, persistence across remount, multi-block files, delete frees
blocks, replace reuses slots, nested directories lifecycle, delete
rules, capacity/usage arithmetic. With an ordinary OrbitaFS disk in QEMU,
the boot counter increments across reboots (1 → 2 → 3 …).
The [Live USB test](live-usb.md#проверка-в-эмуляторе) separately checks
restored files and preferences after a cold restart and compares hashes
of the virtual SATA and NVMe disks.


## Выделение свободных блоков

OrbitaFS хранит число свободных блоков в памяти и ищет следующий блок
по карте битов от предыдущей позиции. После конца тома поиск
возвращается к началу области данных, включая остаток первого слова.
Формат диска не меняется. Пустой файл не занимает блок данных, а при
ошибке записи данных выделенная цепочка снова становится свободной.
Это не добавляет журнал или гарантию атомарной замены файла.

```sh
cargo run --release --locked -p orbita-fs --example storage_allocation_probe
```

В тесте на RAM-диске (65 536 секторов, из них 24 000 заняты тестовым
файлом) цикл записи, чтения и удаления короткого файла ускорился
примерно с 28,4–28,7 до 1,57–1,67 мкс. Это замер работы кода на хосте,
не скорости SSD; совместимость загрузки проверялась отдельно в QEMU.
