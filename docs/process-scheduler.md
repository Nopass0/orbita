# Процессный планировщик Orbita (дизайн stage 2b)

Статус: **не подключён к syscall-шлюзу**. Реализованы и покрыты host-тестами
составные части: постоянный аллокатор кадров, `clone_user_address_space`,
`ProcessTable` и кооперативные переходы состояний
(`fork_from_running`, `block`, `wake`, `restart_syscall`). Ниже — контракт,
под который переписывается syscall-шлюз.

## Модель исполнения

- Один CPU, кооперативная схема: переключение происходит только на
  syscall, когда текущий процесс блокируется (`pipe` пуст/полон,
  `waitpid` без готового ребёнка).
- У каждого процесса свой PML4 (приватные 4 KiB страницы APP-региона) и
  сохранённый `SavedUserContext` с полным набором GPR, `rip`, `rsp`,
  `rflags` и PML4.
- Ядро не приостанавливает свои Rust-фреймы: блокирующий syscall
  перематывает пользовательский контекст на 2 байта назад (на инструкцию
  `syscall`) и после возобновления процесс повторяет вызов. Поэтому
  достаточно одного kernel-стека, а `TSS.rsp0` не меняется.

```mermaid
sequenceDiagram
    participant P as parent (ring 3)
    participant K as kernel dispatcher
    participant C as child (ring 3)
    P->>K: syscall PIPE_READ (empty)
    K->>K: save context, rip -= 2, state=Blocked
    K->>C: resume SavedUserContext (new CR3)
    C->>K: syscall PIPE_WRITE
    K->>C: return bytes
    C->>K: syscall EXIT
    K->>K: state=Exited, wake parent (Ready)
    K->>P: resume restarted PIPE_READ
    P->>K: syscall PIPE_READ
    K->>P: return bytes
```

## Что нужно в syscall-шлюзе (`orbita-arch-x86_64/src/syscall.rs`)

1. На входе `syscall` сохранять полный user-кадр и FPU (`fxsave64`) в
   область кадра; сейчас шлюз хранит только `rcx`/`r11`/`rsp` и XMM0–5.
2. Выход через `orbita_resume_frame(ptr)`: загрузка CR3, `fxrstor64`,
   восстановление GPR и `iretq` в ring 3. Обычный быстрый путь `sysretq`
   остаётся для возврата в тот же процесс.
3. `PROCESS_FORK`: клон `CR3` через `clone_user_address_space`, слот
   ребёнка получает `fork_child()` (rax=0), родитель — pid.
4. `PIPE_READ/WRITE`, `PROCESS_WAIT`: при `-BUSY`/отсутствии ребёнка
   вызвать `restart_syscall` + `block`, выбрать `next_ready()` и
   переключиться; если других процессов нет — вернуть `-BUSY`, чтобы
   SDK-цикл опроса продолжил работу.
5. `EXIT`: кроме корневого процесса, помечать слот `Exited(code)` и
   будить ожидающих; последний процесс возвращает управление через
   существующий `finish_ring3`.
6. `Startup` (pid/uid/env/cwd) хранить в слоте и подменять при
   переключении, чтобы `getpid`/права были корректны.

## Host-проверенная часть

`orbita-process::process_model` содержит тесты:
`fork_duplicates_context_and_sets_return_values`,
`blocking_parent_yields_to_child_and_wake_resumes`,
`block_requires_running_and_wake_requires_blocked`.
`orbita-mm` тестирует `clone_user_address_space`, ядро — живой клон
`USER_PML4` через `PROCESS_CLONE_SELFTEST`.
