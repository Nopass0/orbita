# Этап A — Пейджинг и user-mode (ring 3) 🔄

**Даты:** начат 2026-08-25
**Статус:** в работе (порции 1–5: таблицы, hugepages, dry-run, CR3-переключение
стабильно; дальше — kernel-half и ring 3).
**Цель этапа:** реальные page tables, изоляция приложений, syscalls.

## Цель из roadmap (кратко)

1. Менеджер страничных таблиц (PML4→PDPT→PD→PT) в `orbita-mm`.
2. Свой CR3 на процесс; kernel-half/user-half.
3. Загрузка ELF в user-адреса; user-стек; TSS/RSP0.
4. Syscall-шлюз (syscall/sysret), перехват паник приложений.
5. `run` исполняет приложение в ring3; краш приложения ≠ крах ОС.

## Лог прогресса

### 2026-08-25 — порция 1: модуль пейджинга (таблицы + тесты) 🔄

**Сделано:**
- `crates/orbita-mm/src/paging.rs` — модель 4-уровневых таблиц
  x86_64 над абстрактной «физической памятью» (`FrameAllocator`
  трейт + `Phys`/`Virt` newtype):
  - записи с флагами PRESENT/WRITE/USER/NOEXEC (битовые);
  - `PageTableMapper::map_page(virt, phys, flags)` — прохождение
    PML4→PDPT→PD→PT с ленивым созданием промежуточных таблиц;
  - `translate(virt) -> Option<(Phys, Flags)>`;
  - `unmap_page(virt)`;
  - ошибки (`MapError::{AlreadyMapped, FrameExhausted, Unmapped}`).
- Хост-тесты (7): мап/трансляция раунд-трип, ремап-ошибка, анмап,
  ленивые таблицы создаются по пути, флаги сохраняются, границы
  512-записей, translate несмапленного = None.
- Интеграция с `vm::RegionMap` — план следующей порции (таблицы
  строятся ИЗ регионов).

**Тесты:** +7 host (`cargo test -p orbita-mm` → 15 passed, 0 failed).

**Дальше (порция 2):**
- `RamFrameAllocator` поверх `BootstrapFrameAllocator` (ядро);
- identity-мап всей памяти в новый CR3 + переключение после
  ExitBootServices (осторожно: firmware-таблицы, GOP, APIC MMIO);
- kernel-half (0xFFFF8000_00000000+) для ядра, user — низ;
- hugepages (2MiB) для кучи ядра.


### 2026-08-25 — порция 2: hugepages 2 MiB + identity-маппер 🔄

**Сделано:**
- `orbita-mm/src/paging.rs`:
  - константы `HUGE` (PS-бит), `ADDR_MASK`, `HUGE_ADDR_MASK`,
    `PAGE_SIZE_2M`;
  - `map_2mib(virt, phys, flags)` — huge-запись в PD (без аллокации PT),
    проверка 2 MiB-выравнивания;
  - `translate`/`unmap_page` понимают huge-записи (level PD);
  - `map_identity_2mib(start, end, flags)` — идентичное отображение
    региона огромными страницами, пропуск уже замапленного
    (для инкрементальной пересборки firmware-карты).
- CI-фиксы (тот же день): QEMU smoke — путь pkg-образа (`mv` в
  target/), перебор вариантов OVMF (4M/обычный), guard пустого
  smoke.log; ORBEXEC-тест стал самодостаточным (без артефакта сборки);
  убран дубль `#[test]` в diskfs.

**Тесты:** mm 15→19 (huge мап/транс/анмап, невыравнивание, конфликт
huge↔4K, identity+skip-existing). CI: host-tests снова зелёные.

**Дальше (порция 3):**
- `KernelFrameMemory` — реализация `FrameMemory` поверх реального
  `BootstrapFrameAllocator` ядра (физические фреймы таблиц);
- построение полной identity-карты (0..RAM top + MMIO) в новом PML4;
- переключение CR3 после ExitBootServices + smoke (критическая точка —
  задействовать QEMU-маркеры; откат по бэкап-ветке при triple fault).

### 2026-08-25 — порция 3: KernelFrameMemory + dry-run identity-мап 🔄

**Сделано:**
- `orbita-kernel/src/paging_setup.rs`:
  - `KernelFrameMemory` — `FrameMemory` поверх `BootstrapFrameAllocator`
    (identity-доступ к фреймам таблиц, контракт задокументирован);
  - `dry_run_identity_map` — строит PML4 + identity 0..usable-top (≤1GiB)
    в 2 MiB huge-страницах, спот-проверка translate середины карты,
    **БЕЗ переключения CR3**;
  - `maybe_run_dry_run` — гейт по `/etc/orbita.conf`
    `paging_dry_run=on` (включён в default-конфиг).
- Интеграция в `kernel_main` после применения живого конфига.

**Тесты:** QEMU smoke — `paging dry-run ok: pml4=0x8000 huge_pages=256
span=512 MiB`; boots=1, hello/sysinfo exit=0, panic=0 (ничего не сломано).
Host: workspace 84 passed / 0 failed.

### 2026-08-25 — порция 4: переключение CR3 (реализовано, ВЫКЛ по умолчанию) 🔄

**Сделано:**
- `paging_setup.rs`:
  - `build_full_address_space` — identity-мап ВСЕХ дескрипторов boot map
    (RAM/reserved/ACPI/MMIO, округление границ до 2 MiB) + явные extra
    (GOP-фреймбуфер, LAPIC, IOAPIC);
  - `switch_cr3` (naked-asm `mov cr3`), `maybe_switch_cr3` с гейтом
    `paging_cr3=on|off` в orbita.conf.

**QEMU факты:** переключение выполняется (`paging: cr3 switched to
0xb000`), ОС продолжает часть бута — но крашится дальше. Причина:
покрытие MMIO неполное/некорректное (нужно пройти полный firmware map
с правками атрибутов и точными границами). **Вывод: код готов,
выключен по умолчанию** (`paging_cr3=off`) — ОС работает на таблицах
прошивки, пока порция 5 не закроет карту.

**Тесты:** boots=1, автораны ок (switch off). Со switch — краш после
`config from disk` (см. выше), ничего не маскируем.

**Дальше (порция 5):** полная карта атрибутов дескрипторов
(RX/RW/NOEXEC по типам), ACPI/HPET/PCI-ECAM добавки, последовательная
включаемость + QEMU-перебор, затем user-half и ring 3.

### 2026-08-28 — порция 5: CR3-переключение стабильно (вкл. по умолчанию) ✅

**Диагноз краша порции 4 (два бага):**
1. **Грязные фреймы таблиц.** `BootstrapFrameAllocator::allocate_frame`
   не обнуляет фреймы, а контракт `FrameMemory::alloc_frame` требует
   zeroed. Прохождение PML4→PDPT→PD по мусорным «present»-записям
   писало листья в случайные физические фреймы. Симптомы: на warm-boot
   dry-run рапортовал `huge_pages=0` (таблицы прошлого бута!), MMIO-запись
   в устройство уходила в RAM (AHCI-таймауты `is=0 ci=0 tfd=0`).
2. **Дыры между дескрипторами карты.** Фирменный memory-map не описывает
   весь 32-битный PCI-hole (ECAM/BAR'ы AHCI+e1000 живут в промежутках) —
   первое обращение драйвера после switch = #PF → (без обработчика)
   triple fault → молчаливый ребут.

**Сделано:**
- `orbita-arch-x86_64/src/lib.rs` (cpu):
  - asm-стабы `double_fault/general_protection/page_fault` (Win64: rcx/rdx,
    shadow 32) + `FaultFrame` (err/rip/cs/rflags/rsp/ss);
  - `orbita_x86_64_on_cpu_fault` — печать в serial (#PF добавляет CR2),
    затем halt: fault теперь виден в логе, а не маскируется ресетом;
  - читалки `read_cr2/read_cr3/read_cr4` (диагностика пейджинга).
- `orbita-hw/src/irq.rs`: векторы 8/13/14 в IDT → стабы диагностики;
  `IdtInstallReport.fault_vectors`.
- `orbita-kernel/src/paging_setup.rs`:
  - `KernelFrameMemory::alloc_frame` обнуляет фрейм (контракт соблюдён);
  - `build_full_address_space`: **0..4 GiB целиком** (2048 huge pages —
    все MMIO-дыры закрыты по построению) + дескрипторы >4 GiB (high RAM,
    64-бит MMIO-окна, округление наружу до 2 MiB) + явные extra
    (GOP fb, LAPIC, IOAPIC); skip-existing для пересечений;
    отчёт `AddressSpaceReport` (pml4/huge/span) в serial.
- `config.rs`: `paging_cr3=on` — валидировано, включено по умолчанию.
- CI: маркер `paging: cr3 switched` в обязательные smoke-проверки.

**Тесты (QEMU, q35/512M/smp4/OVMF, свежий + warm диск):**
- cold boot: `cr3 switched to 0xb000 huge_pages=8192 span=16384 MiB`,
  boots=1, все 13 smoke-маркеров, panic=0, fault=0, AHCI-таймаутов=0;
  запись `/bin/orbita-shell.orbexec` на диск (ранее крашившая) проходит;
- warm boot (boots=2): dry-run снова `huge_pages=256` (обнуление
  работает), switch без fault — фреймы прошлого бута перезаписаны чисто.
- Host: workspace 84 passed / 0 failed; kernel build 0 warnings;
  rust-doc (`-D warnings`) чист.

**Дальше (порция 6):** ядро → hi-half (0xFFFF8000…): kernel-half
копируется в каждый новый PML4, identity-low остаётся на переход;
затем GDT/TSS (IST1-3, user-сегменты) и syscall-шлюз (roadmap A.4/A.5).

### 2026-08-28 — порция 6: GDT/TSS + syscall-шлюз + ring 3 self-test ✅

**Сделано:**
- `orbita-arch-x86_64/src/gdt.rs` (новый):
  - кодировщик дескрипторов `encode_segment` (чистая логика, 5 host-тестов,
    включая проверку аппаратных смещений TSS — тест поймал пропущенный
    u64-reserved: sizeof был 96 вместо 104!);
  - селекторы 0x08/0x10 (совместимы с bootstrap-IDT), 0x18/0x20/0x28
    (user32/data/code64, RPL3: 0x23/0x2B — STAR-конвенция sysret),
    0x30 (TSS64);
  - `TaskStateSegment` (rsp0 + IST1..3 на статик-стеках 16K/4K);
  - `install_kernel_gdt()`: lgdt + перезагрузка DS/ES/SS + CS через
    `retfq` + ltr. **Грабли:** `push {0:x}` пушит 2 байта, а `retfq`
    извлекает 16 — RSP уезжал на 6 байтов, стек каллера разрушался
    (мусор в последующих println). Нужен qword-push.
- `orbita-arch-x86_64/src/syscall.rs` (новый):
  - MSR STAR/LSTAR/FMASK + EFER.SCE (rmw — не затирает NXE-состояние);
  - asm-вход: сохранение user rsp/rcx/r11, переключение на отдельный
    kernel-стек (16 KiB .bss), перемешивание аргументов SysV→Win64
    (rdi/rsi → rdx/r8), вызов Rust-диспетчера, `sysretq`;
  - SYSCALL_DONE-путь: восстановление сохранённого kernel-rsp + `ret`
    (ring3-roundtrip возвращается в Rust-вызвавшего);
  - `enter_ring3(rip, rsp)`: iretq-трамплин (SS=0x23, CS=0x2B, IF=1);
  - v1-диспетчер: ECHO (0x1000) / DONE (0x1001) — SDK-миграция на
    syscall-номера следующей порцией.
- `orbita-kernel/src/paging_setup.rs`: `maybe_ring3_selftest` —
  ремап app-региона 0x10000000 на 4 KiB USER-страницы (unmap huge +
  256×map_page над ЖИВЫМ CR3), запись 25-байтового stub
  (mov rax,ECHO; mov rdi,magic; syscall; …DONE; syscall), вход в
  ring 3, `sti` после возврата; гейт `ring3_test=on` (default).
- `main.rs`: GDT сразу после bootstrap-IDT + строка в boot-лог.

**Тесты (QEMU q35/512M/smp4, 3 бута подряд):** все 16 smoke-маркеров ×3,
`ring3: syscall echo received` → `done syscall — resuming kernel context`
→ `ring3: roundtrip ok=true syscalls=2`, бут продолжается (orbitafs/
process/vfs), boots=1, panic=0, fault=0. Host: 89 passed / 0 failed
(+5 GDT). **Ring 3 + syscall/sysret доказаны в живой ОС** — вход iretq
CS=0x2B, возврат sysretq, ядро продолжает бут.

**Честно о граблях этой порции:** первый вариант фризился посреди
println после roundtrip (рандомный RIP в PCI-дыре, кодген-чувствительно:
ушло при выносе atomic-чтения из format_args + sti + доп. печати;
root-cause до конца не доказан — оставлено под наблюдением, #PF/#GP-
диагностика на страже). Intel-синтаксис LLVM: `;`-комментарии в
global_asm невалидны (нужен `#`), `o64`-префикс не принимается
(суффиксы `iretq`/`sysretq`/`retfq` работают).

**Дальше (порция 7):** SDK-миграция на syscall-номера (ABI v2),
ELF в user-адреса (база 0x400000, user-стек 0x7FFF…), `run` в ring3,
#PF в user → kill процесса (roadmap A.5/A.6/A.7).

### 2026-08-28 — порция 7: приложения в ring 3 (SDK на syscall'ах) ✅

**Сделано:**
- `orbita-abi`: транспорт ABI v2 — `SyscallReq`-блок (nr + 4 аргумента +
  ret, rdi = указатель на блок) + номера операций (`nr::STDOUT_WRITE`,
  `FS_READ/WRITE/LIST/DELETE`, `TIME_MS`, `OS_INFO`, `NET_INTERFACES`,
  `EXIT`).
- `orbita-arch-x86_64/syscall.rs`:
  - перегружаемый диспетчер (`set_dispatcher`) — ядро ставит свой;
  - флаг ring0-возврата: **SYSRET всегда возвращается в ring 3**, поэтому
    syscall из CPL0 (pre-switch автораны) возвращается `popfq; jmp rcx`;
  - флаг завершения ring3 (`finish_ring3`) — EXIT разворачивает
    исполнение в сохранённый контекст ядра, rax = код выхода;
  - enter_ring3 сохраняет/восстанавливает **RDI/RSI + XMM6-15** —
    Win64-callee-saved, но SysV-volatile: приложение их трёт, ядро
    после возврата жило с мусорными регистрами (#GP на первом же
    format!/аллокации — найдено дампом байтов из fault-обработчика).
- `orbita-sdk`: весь `sys` переведён на syscall-транспорт (таблица
  игнорируется — один бинарь работает и в ring0, и в ring3); heap —
  bump-аллокатор в user-регионе (0x10080000, 256 KiB); panic печатает
  и делает exit(-1) — в ring3 паника приложения больше не вешает ОС.
- `orbita-kernel/abi.rs`: `syscall_entry` — полный диспетчер над теми же
  глобалами (fs/stdout/os/net/time/exit) с валидацией указателей
  req/буферов по user-региону (в ring3; ring0 — доверие ядровой памяти);
  `exec_native(..., ring3)` — ELF грузится в USER-регион, user-стек
  в его вершине (0x100FFFF8), вход `enter_ring3`, выход по EXIT.
- `main.rs`: шлюз+диспетчер ставятся сразу после GDT (syscalls работают
  уже в ring0-авторанах); второй проход autorun (**autorun3**) после
  CR3-switch гоняет все установленные приложения в ring3 (`apps_ring3=on`
  в конфиге); `run` из shell'а тоже ring3 (fallback ring0).

**Тесты (QEMU q35/512M/smp4, 3 бута):** `autorun3 hello exit=0 ring3` +
`autorun3 sysinfo exit=0 ring3` ×3, boots=1, faults=0, все прежние
маркеры; host 89/0; SDK `cargo check` под unknown-none чист.

**Грабли порции (все — в логах выше, кратко):** syscall из CPL0 →
sysret демотирует в ring3 на kernel-страницах (#PF err=0x5 пойман
хендлером); Rust-атомик и asm-символ = «две переменные» (писали в одну,
читали из другой — корень загадочного фриза порции 6!); Intel-синтаксис:
`qword ptr`, `#`-комментарии; RDI/RSI Win64-callee-saved.

**Дальше (порция 8):** #PF/#GP в ring3 → kill процесса (не halt ядра),
ядро продолжает (roadmap A.7); fork/exec per-process PML4; kernel-half
0xFFFF8000…; sdk-стек глубже/ворот больше 3 аргументов.

### 2026-08-29 — порция 8: fault в ring3 убивает процесс, ядро живёт ✅

**Критерий приёмки этапа A закрыт:** «намеренный #PF убивает процесс,
ядро продолжает» — доказывается КАЖДЫЙ бут (fault-проба в self-test).

**Сделано:**
- `orbita-arch-x86_64/syscall.rs`:
  - `RING3_ACTIVE` (Rust-атомик, ставится/снимается обёрткой
    `enter_ring3` — без split-brain: читают/пишут только Rust);
  - asm `orbita_x86_64_ring3_kill_restore` — разворот из fault-хендлера
    в сохранённый контекст ядра (RDI/RSI/XMM6-15), rax = сентинел
    `FAULT_KILL_SENTINEL` (0xCAFEF139);
  - `kill_ring3_from_fault() -> !`.
- fault-хендлер: `cs&3==3 && ring3_active()` → печать диагностики +
  kill (never returns); прочие fault'ы — прежний halt ядра.
- `abi.rs::exec_native(ring3)`: сентинел → `REPORTED_EXIT=139`
  (конвенция «убит сигналом 11»).
- self-test: fault-проба — стаб читает kernel-only страницу
  (0x0300_0000, identity-карта без USER) из ring3 → #PF err=0x5
  cs=0x2B → kill → печать `fault-kill ok=true (kernel alive)`;
  печать — **raw-serial** (без fmt/мьютекса — см. грабли).
- CI-маркер `fault-kill ok=true`.

**Тесты (3 бута QEMU):** kill-fired=1/kill-ok=1/fault-lines=1 ×3
(единственный FAULT — намеренная проба), ring3 hello+sysinfo exit=0,
boots=1, vfs/shell живут; host 89/0.

**Грабли:** fmt-машинерия после fault-kill unwind надёжно падает
(прыжок в мусор — пойман halt-ом на стабе в CPL0; EXIT-путь fmt
работает) — v1-обход: raw-serial печать сразу после kill; корень
(вероятно недовосстановленное состояние в kill-пути) — под
наблюдением, #PF-диагностика ловит. Хвост `syscall(DONE)` в
fault-стабе был ошибкой (убитый процесс не рапортует) и давал
фантомный сисколл + дедлок SERIAL — убран.

**Дальше (порция 9):** per-process PML4 + kernel-half 0xFFFF8000…,
fork/exec (A.8), per-CPU GS + swapgs (A.9); diagnosis fmt-after-kill.

### 2026-08-29 — порция 9: per-process адресное пространство (user CR3) ✅

**Сделано:**
- `paging_setup.rs`:
  - `build_user_address_space` — user-PML4 клонирует kernel-цепочку
    (PML4/PDPT/PD, кроме пути к app-региону) и вживляет приватную
    USER-цепочку: PD[0x80] → PT со 256 USER-страницами app-региона.
    Ring 3 видит ровно одно окно — свой регион; ядро/heap/MMIO —
    supervisor (читать/писать нельзя);
  - `enter_user_address_space` / `restore_kernel_address_space` —
    CR3-переключатели вокруг ring3-исполнения (обе карты identity
    мапят ядро — переключение безопасно на лету);
  - USER-ремап app-региона УБРАН из kernel-таблиц (`map_app_region_user`
    удалён) — ring3 существует только под user CR3.
- `abi.rs::exec_native(ring3)`: CR3 → user перед `enter_ring3`, обратно
  на kernel после выхода/kill.
- Self-test: roundtrip и fault-проба под user CR3, маркер
  `ring3: user address space ready (pml4=…)`; CI-маркер добавлен.

**Тесты (3 бута):** `user address space ready` + `fault-kill ok=true` +
ring3 hello/sysinfo exit=0 ×3, boots=1, единственный FAULT — намеренная
проба; host 89/0; build 0 warnings.

**Архитектурное значение:** каркас fork/exec готов — второй user-PML4 с
другим регионом = отдельное адресное пространство процесса; kernel-half
(0xFFFF8000…) встанет сюда же копированием hi-entries (сейчас весь
kernel — identity low-half, что задокументировано как v1-ограничение).

**Дальше (порция 10):** fork/exec с отдельными регионами (v2 isolation),
hi-half kernel (A.2 завершение), per-CPU GS + swapgs (A.9),
диагноз fmt-after-kill.

---

*(шаблон порции: дата → Сделано/Тесты/Дальше; статусы: ⬜ planned,
🔄 in progress, ✅ done, ⚠️ blocked)*

**Дополнение (тот же день):** kill/done-пути восстанавливают ПОЛНЫЙ
Win64 callee-saved набор (RBX/RBP/R12-15 добавлены к RDI/RSI/XMM6-15) —
kill-развязка перескакивает эпилог fault-обработчика, его рабочие
регистры не должны утекать в ядро (вероятный корень fmt-after-kill
фриза порции 8). 3 бута стабильны.

### 2026-08-29 — порция 10: безопасность ELF-лоадера + hi-half kernel ✅

**Сделано:**
- `orbita-abi::APP_IMAGE_LIMIT` (0x10080000) — общий контракт границы
  «линкованный образ | bump-heap SDK»; `RegionHeap::BASE` SDK теперь
  ссылается на него.
- `load_elf` (kernel/abi.rs) — **валидация безопасности**: entry и
  каждый PT_LOAD (p_paddr..p_paddr+p_memsz, без overflow) обязаны
  лежать в [APP_LOAD_BASE, APP_IMAGE_LIMIT) — крафтовый ORBEXEC больше
  не может писать в память ядра через лоадер (`SegmentOutOfRange` /
  `EntryOutOfRange`).
- Негативный бут-тест: сгенерированный ELF с PT_LOAD на 0x1F000000 →
  `elf: out-of-region segment rejected` (каждый бут, CI-маркер).
- Hi-half алиас (A.2): 0..4GiB продублированы на
  0xFFFF_8000_0000_0000 — каноническое kernel-окно, наследуемое всеми
  user-PML4 (клонирование ent'ей != 0); проба `paging: hi-half alias
  ok` после switch. Ядро пока исполняется на identity — hi-half как
  структурный задел под A.2-завершение.

**Тесты (3 бута):** hihalf=1 / elf-reject=1 / SECURITY-HOLE=0 /
kill-ok=1 / ring3-приложения / boots=1 ×3; host 89/0; SDK unknown-none
чист; доки чисты.

**Дальше (порция 11):** перевод исполнения ядра в hi-half (полный
A.2), fork/exec с раздельными регионами, per-CPU GS (A.9).

### 2026-12-03 — резерв непрерывной кучи при загрузке 🔄

- Ядро по-прежнему предпочитает 256 МиБ, но при отказе UEFI пробует 128 МиБ.
  Аллокатор и диагностика получают фактически выделенное число страниц.
  Ранний вывод при отказе не использует кучу.
- Проверено в QEMU/OVMF: q35 с 512 МиБ и `qemu64` выбрал 128 МиБ;
  q35 с 1024 МиБ и `Nehalem` выделил 256 МиБ. В обоих случаях прошли
  все текущие проверки serial smoke, включая запуск приложений в ring 3 и DHCP.
- Добавлены 3 host-теста политики выбора кучи. Зелёные host-suite,
  `cargo kernel` со строгими предупреждениями, упаковка приложений
  и строгий rustdoc. Физическое железо этим прогоном не проверялось.

## 2026-12-12 — расширенный профиль приложений 🔄

- `orbita-abi`, `main.rs`, `paging_setup.rs`, `abi.rs` согласуют резерв 8 МиБ,
  четыре страницы по 2 МиБ и границы классических и расширенных ELF.
  При отказе UEFI загрузчик и проба ring 3 не используют этот диапазон.
- ✅ Два новых ABI-теста, 8 тестов упаковщика, обе release-сборки ядра.
- 🔄 WHPX не инициализировался, гипервизор Windows не активен. Нужно проверить
  загрузку и сохранение состояния родителя при запуске дочернего приложения.

## 2026-12-12 — PID и состояние вложенных запусков 🔄

- В `orbita-process` и `orbita-kernel/src/abi.rs` добавлены PID,
  проверка параметров PROCESS_SPAWN_EX, отдельные потоки вывода, EOF
  и освобождение файловых блокировок по PID. Код выхода занимает все 32 бита.
- ✅ 7 тестов startup и 2 теста locks на хосте, 665 тестов workspace
  в сумме, обе release-сборки ядра, проверка SDK и rustdoc.
- 🔄 WHPX вернул `No accelerator found` до UEFI. Остаётся проверить
  восстановление образа и захват вывода в ring 3. Для параллельных
  процессов нужны независимые адресные пространства и планирование.

## 2026-12-12 — сетевые операции ABI 🔄

- `abi.rs` и `orbita-abi` добавляют операции 74–77 для закрытия
  направлений, чтения и просмотра TCP, локального адреса и UDP-фильтра.
  Исправлен знак ошибок SOCKET_SEND и FS_LOCK. При отправке пустого UDP
  указатель на пустой буфер не разыменовывается.
- ✅ 673 теста workspace и обе release-сборки ядра.
- 🔄 Требуется проверка новых операций из ring 3 на аппаратном ускорителе.

## 2026-12-12 — сетевые вызовы из ring 3 🔄

- В `orbita-abi` и `orbita-kernel/src/abi.rs` добавлены режимы чтения
  TCP, URG при отправке, TTL при открытии и операции 95–97 для inline,
  лимита отправки и keepalive. Граница пользовательского буфера
  проверяется на весь запрошенный снимок.
- ✅ WHPX, C и C++ в ring 3, коды 23 и 27, roundtrip и fault-kill прошли.
- 🔄 Следующий шаг — пробуждение при готовности NIC без опроса.

## 2026-12-12 — RX IRQ e1000 и TCP 🔄

- В `orbita-arch-x86_64` добавлены ISR для ICR/EOI и сон через STI/HLT
  с одноразовым LAPIC. ABI 98 ожидает сетевое событие, 99 управляет TCP.
- ✅ WHPX, C и C++ в ring 3 получили отложенные UDP-ответы, ядро
  зарегистрировало пробуждение по RX IRQ. Roundtrip и fault-kill зелёные.
- 🔄 Ожидание и регистрация IRQ пока привязаны к BSP.

## 2026-12-21 · ✅ Независимые адресные пространства окон

`orbita-mm/src/paging.rs::map_private_user_space` выдаёт приложению
отдельные страницы APP. В `abi/background.rs` задание владеет корнем,
дескрипторами, контекстом и состоянием семьи. Планировщик учитывает
кадры, обещанные приостановленным семьям для COW. В
`orbita-arch-x86_64/src/syscall.rs` возобновление восстанавливает CR3,
регистры и FPU, вложенный вход сохраняет признак активного родителя.

В числе 879 пройденных тестов workspace проверены независимые
отображения и освобождение страниц, а также отказ при нехватке кадров.
В QEMU WHPX шесть процессов открыли окна. Закрытие и повторный запуск
Настроек, синхронный `run hello` и второе вычисление Калькулятора прошли
за одну загрузку. Далее нужен длительный прогон с fork и нехваткой памяти.
На задачу при старте выделяется 8 МиБ данных.

### 2026-12-21 · ✅ Изолированные кванты ring 3 на AP

В `orbita-arch-x86_64/src/ap_user.rs` добавлены локальные GDT, IDT,
TSS, SYSCALL, LAPIC и сохранение FXSAVE. Переход к таблицам ядра предшествует
возврату контекста. `syscall.rs` принимает остановленный кадр через
`dispatch_stopped` и `tick_stopped`. В `abi/background.rs` BSP получает
эксклюзивный доступ к адресному пространству до вызова службы или
освобождения страниц.

В крейте архитектуры прошёл 21 тест, в том числе проверки PID
владельца, сохранения контекста и пересечений по TSC. Отдельный тестовый
пакет `cpu-probe` прошёл проверку вычислений на хосте. В QEMU WHPX
два процесса завершили расчёт после 48 и 50 вытеснений. Третий получил
код 139 при недопустимой инструкции, следующий завершился с 0.
Семейства с fork или exec пока сохраняют путь BSP. Далее проверить
смешанную длительную нагрузку с COW и сигналами.
[Архитектура и повторение теста](../parallel-apps.md).

## 2026-12-21 · ✅ Передача запросов между процессом и окном

В `orbita-kernel/src/abi/background.rs` и `orbita-ui/src/view_updates.rs`
добавлены регистрация окна по PID, проверка диапазонов и одно активное
сообщение на процесс. Если окно закрыто до завершения запуска, зарезервированный
ID не выдаётся новому окну повторно. Код процесса читает и записывает
только свою копию данных. Рабочий стол владеет очередью и фокусом.

Два теста обмена проверили порядок, повторную доставку, короткий буфер,
границу размера и UTF-8. Ещё два теста проверили привязку к PID и типы
медиаокон. В QEMU два вычислительных процесса и процесс после ошибки
инструкции завершились с кодом 0. Далее проверить закрытие окна при
длительном чтении с физического диска. [Контракт](../ui-workspaces.md).

## 2026-12-22 · ✅ Подготовка памяти при простое

В `orbita-kernel/src/abi/background.rs` функция `warm_launch` пополняет
запас страниц частями до 64 КиБ за итерацию. Запас ограничен двумя
регионами по 16 МиБ с проверкой свободной памяти. `orbita-mm` выделяет
страницы группами. В `sdk/rust-std/app.ld` учтены отдельные профили кучи
4 и 12 МиБ. Повторное обнуление уже подготовленных страниц исключено.

Пройдены 32 теста памяти и проверка SDK для x86_64-unknown-none.
В QEMU после подготовки 4096 страниц этап `mapping+elf` занимал 0–2 мс.
Подготовка окна и первый кадр измеряются отдельно. Далее проверить
удержание запаса при давлении на память и нескольких одновременных запусках.

## 2026-12-22 · ✅ Расширение пользовательской кучи

В `orbita-mm/src/paging/arena.rs` добавлено отображение частной памяти в
отдельном слоте PML4. В `scheduler/heap.rs` резервируются обнулённые
страницы с учётом отложенных копий COW, при fork расширение копируется,
при вложенном запуске временно отключается. `HEAP_GROW` доступен из
`sdk/c/heap.c` для C и Rust std. Начальный участок 16 МиБ сохранён.

Два новых теста проверили пересечение границ таблиц, изоляцию, неполное
выделение и переполнение. В госте `cc --memory` проверил 6144 страницы
одного блока 24 МиБ. 🔄 Далее разгрузить синхронное выделение и возврат
больших блоков, перейти к отложенным отображениям.
[Схема](../native-compiler.md).

### 2026-12-22 · ✅ Клонирование и замена образа

В `paging.rs` новый корень исключает приватный слот исходной кучи.
В `paging/cow.rs` и `scheduler.rs` проверка памяти для exec учитывает
освобождаемые страницы текущей кучи и требует свободную нулевую страницу
до замены образа. В `sdk/c/heap.c` malloc использует свободный хвост арены,
а realloc по возможности расширяет последний блок без копирования.

Два новых теста проверяют отсутствие чужого слота и границы резерва
для exec. Оба варианта `tests/ports/heap-host.c` прошли с фиксированной
и расширяемой кучей. Дальше измерить время роста при дефиците памяти.

### 2026-12-22 · ✅ Повторное выделение страниц DMA

При переподключении USB-мыши в Live обнаружилась потеря свободных
областей в `orbita-mm/src/lib.rs`. Если выравнивание оставляло зазор
перед буфером, а после него места для блока уже не было, `FreeList::allocate`
обрывал список. Теперь зазор сохраняет ссылку на следующий блок.
Новый тест выделяет по две страницы из разных областей, разделённых
занятым блоком. До правки тест падал при втором выделении. После неё
все 37 тестов `orbita-mm` прошли, в том числе 16 повторов этого сценария
с проверкой восстановления исходного объёма свободной памяти.
