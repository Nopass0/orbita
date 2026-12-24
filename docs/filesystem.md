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
next 32 sectors  inode table (128 B per inode, 4 per sector)
data_start..     data blocks: 8-byte next pointer + 504 B payload
```

Inodes carry `kind` (file/dir), `parent` (directory inode), name (≤56 B),
size and first block. Slot 0 is the immutable root directory `/`.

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
