# Драйверная платформа Orbita

Единый контракт для всех драйверов: `orbita-drivers/src/driver.rs`.

## Контракт

```rust
pub trait Driver {
    fn name(&self) -> &'static str;              // "ahci-storage", "ethernet"
    fn class(&self) -> DeviceClass;              // Storage | Input | Net | ...
    fn probe(&self, device: &DeviceProbe) -> bool;   // моё ли устройство?
    fn attach(&mut self, device: &DeviceProbe) -> Result<(), &'static str>;
    fn start(&mut self) -> Result<(), &'static str>;
    fn handle_irq(&mut self) {}                  // опционально
    fn stop(&mut self) {}
    fn as_any(&mut self) -> &mut dyn Any;        // для downcast сервисами
}
```

`DeviceProbe` — наблюдение устройства: PCI (адрес, vendor/device id,
class/subclass, MMIO BAR-ы) или legacy (`ps2-keyboard`).

## Пайплайн привязки

```mermaid
flowchart TB
    PCI[PciInventory::scan] --> PROBES[DeviceProbe: PCI + MMIO BARs]
    LEGACY[Legacy-пробы: ps2-keyboard] --> PROBES
    PROBES --> BIND{DriverManager::bind_all}
    BIND -->|обычная сборка| D1[ahci-storage]
    BIND -->|probe?| D2[ps2-keyboard]
    BIND -->|probe?| D3[ethernet]
    BIND -->|8086:2415| D4[ac97]
    D1 --> A1{attach: ABAR, BM, порт 0/1}
    D2 --> A2{attach: i8042 probe}
    D3 --> A3{attach: PCI ID, DMA, состояние линии}
    D4 --> A4{attach: AC97, DMA PCM}
    A1 -->|Ok| S[start → готово]
    A2 -->|Ok| S
    A3 -->|Ok| S
    A4 -->|Ok| S
    A1 -.->|Err| REP[BindReport: причина]
    A3 -.->|Err| REP
    A4 -.->|Err| REP
    S --> SVC[Сервисы ядра: downcast по имени<br/>take_disk / take_nic / dispatch_irq]
```

```
kernel_main:
  probes = pci_probes(&PciInventory) + legacy-пробы
  let (mut manager, report) = bind_builtin_drivers(&probes, network_dma32);
  // manager.bind_all: для каждого устройства — первый драйвер,
  // чей probe+attach+start успешен, забирает устройство
```

Регистрация драйверов — `bind_builtin_drivers` (kernel/src/drivers.rs);
внешние драйверы-пакеты будут добавляться `manager.register(...)` (этап
«драйверы как пакеты» в roadmap).

## Реальные драйверы (референсы)

Для конкретных моделей см. [матрицу железа и CPU](hardware-matrix.md)
и [список Ethernet-контроллеров](drivers/ethernet.md).

| Драйвер | Файл | Что демонстрирует |
|---|---|---|
| `ahci-storage` | kernel/src/drivers.rs | Только обычная сборка. PCI-класс 01/06/01, BAR5, DMA, два диска на одном контроллере |
| `ps2-keyboard` | kernel/src/drivers.rs | legacy-устройство, i8042 |
| `ethernet` | kernel/src/drivers.rs + orbita-hw/src/network.rs | Intel e1000/e1000e, virtio-net и RTL8139, выбор карты с сигналом, очереди RX/TX и опрос |
| `ac97` | kernel/src/drivers.rs + orbita-hw/src/ac97.rs | Intel 8086:2415, буферизация стерео PCM при 48 кГц |

В [Live USB](live-usb.md) тип `AhciStorageDriver` и его регистрация
исключены при компиляции. Отдельная служба [xHCI](drivers/xhci-pci.md)
обслуживает ввод и профиль на загрузочной флешке после выхода из UEFI.
Если профиль недоступен, пользовательский каталог остаётся в RAM.
Пакеты устанавливаются из образа, встроенного в EFI.

## Сервисный доступ

```rust
// получить конкретный драйвер по имени:
let disk = driver_manager
    .by_name_any("ahci-storage")
    .and_then(|any| any.downcast_mut::<AhciStorageDriver>())
    .and_then(|d| d.take_disk());
```

## Свой драйвер — чеклист

1. `impl DriverTrait for MyDriver` (probe — по PCI id или class/subclass,
   либо legacy-строка).
2. В `attach`: взять BAR (`device.pci_mmio_bar(n)`), включить bus master,
   инициализировать железо; тяжёлое — в `start`.
3. Зарегистрировать в `bind_builtin_drivers` (или своим `register`).
4. Прерывания: `DriverManager::assign_irq(name, vector)` + `dispatch_irq`.
5. Тесты чистой логики (кольца/парсеры) — host-side `#[cfg(test)]`.

## Контракты по классам (roadmap: семейства)

`BlockDriver` / `NetDriver` / `InputDriver` / `DisplayDriver` — унифицируют
сервисный слой над драйверами одного класса; сейчас трафик идёт через
конкретные типы (`AhciSectorDisk`, `NetworkDevice`) после `downcast_mut`.

## Ранняя консоль COM1

`orbita-platform::init_early_console` сообщает размер серии
`Orbita OS: COM1 tx_batch=16` либо `tx_batch=1` перед началом журнала
загрузки. В `orbita-arch-x86_64::serial` после настройки FCR проверяются
биты FIFO и код прерывания в IIR. Для совместимого с 16550A передатчика
один признак THRE разрешает записать до 16 байт. При неизвестном ответе,
включая `0xff` и повтор записанного в FCR значения `0xc7`, а также до
настройки порта состояние читается перед каждым байтом.
См. [регистры IIR и LSR в спецификации TI TL16C550C](https://www.ti.com/lit/ds/symlink/tl16c550c.pdf).

Число оставшихся мест действует только внутри одного вызова под
блокировкой консоли. Части форматированного текста и завершающие CRLF
используют общую серию. Непрерывный участок от двух байт до остатка
серии передаётся одной инструкцией `rep outsb` прямо из исходной строки.
Каждый вызов `write_str` отправляет и короткий остаток до возврата
форматтеру. Одиночный байт, эхо клавиатуры и аварийный вывод через
новый `SerialPort::com1()` используют обычный `out`. Следующий вызов
консоли заново проверяет THRE.
