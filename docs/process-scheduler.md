# Процессный планировщик Orbita (этап 2d)

Планировщик на BSP переключает процессы ring 3 по прерываниям LAPIC,
а также при блокировке и завершении через syscall. Ядро не вытесняется.

## Квант процесса

После успешного `fork` ядро включает периодический тик с интервалом
1 000 000 отсчётов LAPIC. Длительность в миллисекундах зависит от частоты
таймера. Каждый тик из ring 3 даёт следующему готовому процессу очередь
на исполнение. Когда остаётся один живой процесс, ядро отключает вызов
планировщика и сохраняет периодический режим для зарегистрированного
пользовательского обработчика, если он есть.

```mermaid
flowchart TD
    IRQ[Таймер LAPIC, EOI] --> CS{Прерван ring 3?}
    CS -->|Нет| R[iretq]
    CS -->|Да| U[Подготовить upcall при попадании RIP в диапазон]
    U --> T{Включён тик процессов?}
    T -->|Нет| R
    T -->|Да| F[Сохранить GPR, CR3, FXSAVE64 и аппаратный кадр]
    F --> N{Есть готовый процесс и разрешено переключение?}
    N -->|Нет| A[Восстановить текущий кадр]
    N -->|Да| S[Сохранить кадр и пометить текущий процесс Ready]
    S --> P[Сменить Startup и состояние upcall, загрузить CR3]
    P --> X[Восстановить FPU и GPR выбранного процесса]
    A --> R
    X --> R
```

В `orbita_timer_preempt` значения RIP, RFLAGS и RSP берутся из аппаратного
кадра на стеке TSS. RCX и R11 сохраняются как обычные регистры. При
вытеснении планировщик не перематывает RIP. Если на том же тике подготовлен
upcall, адрес обработчика попадает в сохранённый кадр, а исходный RIP
остаётся в состоянии этого процесса до `THREAD_RESUME_PC`. При `execve`
регистрация сбрасывается. Переход между процессами переносит владение
`Startup` без выделения памяти в IRQ.

## Модель исполнения

- У каждого процесса свой PML4 (приватные 4 KiB страницы APP-региона) и
  сохранённый `SavedUserContext` + FXSAVE64-образ.
- Ядро не приостанавливает свои Rust-фреймы: блокирующий syscall
  перематывает пользовательский контекст на 2 байта назад (на инструкцию
  `syscall`) и после возобновления процесс повторяет вызов. Поэтому
  достаточно одного kernel-стека, а `TSS.rsp0` не меняется.
- Вход в `syscall` сохраняет полный кадр (`ResumeFrame`: GPR, `rip`,
  `rsp`, `rflags`, `cr3`, `fxsave64`) в статический буфер. Если планировщик
  выбрал другой процесс, asm-эпилог вместо `sysretq` загружает `cr3`,
  делает `fxrstor64`, восстанавливает GPR и возвращается в ring 3 через
  `iretq`.
- `PROCESS_FORK` (142) клонирует живой USER PML4 через постоянные кадры и
  создаёт слот ребёнка с тем же контекстом и `rax = 0`; родитель продолжает
  работу и получает pid ребёнка.
- `PIPE_READ`/`PIPE_WRITE` при `-BUSY` и `PROCESS_WAIT` при живом ребёнке
  блокируют текущий процесс и переключаются на следующий готовый.
- `EXIT` ребёнка пишет статус в таблицу `CHILDREN`, будит родителя и
  переключает на него; `EXIT` корневого процесса по-прежнему разворачивает
  `finish_ring3` к `exec_native`.
- `Startup` (pid/uid/cwd/capabilities) хранится в слоте и подменяется при
  переключении. Кадры клонированного адресного пространства освобождаются
  при `reap` и в `end_root`.

```mermaid
sequenceDiagram
    participant P as parent (ring 3)
    participant K as kernel dispatcher
    participant C as child (ring 3)
    P->>K: syscall PIPE_READ (empty)
    K->>K: save ResumeFrame, rip -= 2, state=Blocked
    K->>C: resume SavedUserContext (new CR3, fxrstor64, iretq)
    C->>K: syscall PIPE_WRITE
    K->>C: return bytes
    C->>K: syscall EXIT(7)
    K->>K: state=Exited, record_child, wake parent
    K->>P: resume restarted PIPE_READ
    P->>K: syscall PIPE_READ
    K->>P: return bytes
```

## Реализация

- `crates/orbita-arch-x86_64/src/syscall.rs`: `ResumeFrame` (672 байта,
  `fpu` на смещении 160, host-тест `resume_frame_offsets_are_stable`),
  захват кадра в `orbita_x86_64_syscall_entry`, путь возобновления
  `orbita_resume_frame`, `captured_frame`/`request_switch`.
- `crates/orbita-process/src/process_model.rs`: `ProcessSlot::fpu`,
  `fork_with_context`, `spawn_at`, `save_frame`, `has_live_child`.
- `crates/orbita-kernel/src/scheduler.rs`: `begin_root`/`end_root`,
  `fork_current`, `block_current`, `exit_current`, `reap`,
  `has_live_child`, `suspend`/`resume` для синхронного `spawn`.
- `crates/orbita-kernel/src/abi.rs`: op `PROCESS_FORK`, блокировки pipe/wait,
  `EXIT` не-корневого процесса, `begin_root`/`end_root` вокруг ring 3.
- POSIX `execve` (`PROCESS_EXEC`, 143): zeroes the APP region under the
  process's CR3, loads the new ORBEXEC/ELF image, preserves pid/parent/open
  pipes and uid/gid, re-applies file capabilities and set-id bits, resets
  `SavedUserContext` via `SavedUserContext::exec_image`, and requests a
  self-switch so the asm epilogue `iretq`s into the new entry.
- SDK: `orb_process_fork`, POSIX `fork()` (`sdk/c/fork.c`),
  `orb_process_exec`, POSIX `execve()` (`sdk/c/exec.c`).

## Гостевая проверка

`tests/ports/c/fork-probe.c` (`auto=1`, mixed smoke): родитель создаёт pipe,
делает `fork()`, ребёнок пишет `fork-child` и выходит с кодом 7; родитель
блокируется в `read`, просыпается после записи, `waitpid` возвращает 7;
затем второй `fork()` и `waitpid` блокируются, пока ребёнок не выйдет с 9.

Третий ребёнок вычисляет в цикле и выходит с кодом 11. Родитель чередует
вычисления и `waitpid(WNOHANG)`, не блокируясь. В циклах процессы проверяют
разные значения XMM3. При отсутствии вытеснения родитель исчерпывает лимит
из 32 попыток и возвращает ошибку. Успех подтверждают строки
`[app] fork-probe: timer child=… status=11 round=…` и
`autorun3 fork-probe exit=0 ring3`.

`tests/ports/c/exec-probe.c` (`auto=1`): ребёнок после `fork()` вызывает
`execve("/apps/wait-child.orbpkg", argv, envp)`; образ заменяется на
`wait-child`, который выходит с 42, а родитель получает `waitpid` со
статусом 42 для того же pid. Лог QEMU:
`[app] child exit code=42 (cooperative switch)`,
`[app] exec-probe: child=19 status=42`, `autorun3 exec-probe exit=0 ring3`.

## Ограничения

- `execve` сохраняет только argv/envp/cwd, uid/gid и capabilities; нет
  `FD_CLOEXEC` и очистки блокировок открытых файлов.
- Вытеснение требует настроенного LAPIC и работает на BSP. Длительные
  операции ядра и вложенный синхронный запуск могут задержать переключение.
- `fork` копирует все 2048 страниц APP-региона (2055 кадров на процесс),
  без copy-on-write.
- Синхронный `spawn_ex` остаётся эмуляцией с приостановкой родителя;
  `fork` внутри него отклоняется (`-UNSUPPORTED`).
- Нет групп процессов, осиротевших детей и доставки сигналов при выходе;
  `WUNTRACED` не различается.
