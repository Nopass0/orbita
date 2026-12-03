# Orbita Runtime And Concurrency

This document defines the execution-layer contract for Orbita OS.

## Scope

The runtime layer is separate from `kernel`, `mm`, `video`, and `platform`.
It owns execution policy, synchronization, thread metadata, and async driving.

## Crate split

- `orbita-sync` provides synchronization primitives and one-time initialization.
- `orbita-threading` provides thread identity, stack bounds, lifecycle state, and registry contracts.
- `orbita-scheduler` provides ready-queue policy and next-thread selection.
- `orbita-async` provides futures execution and wake contracts.
- `orbita-runtime` ties the pieces together into a boot-time runtime facade.

## Invariants

- The runtime layer must remain `no_std`.
- Synchronization primitives must expose safe call-site APIs.
- The scheduler decides order, not hardware context switching.
- Async execution is cooperative until preemption is added.

## Per-CPU ready queues

`PerCpuScheduler` provides queue policy for a fixed logical CPU topology with CPU 0
as the bootstrap processor. `enqueue` places pinned threads on their assigned CPU
and uses the caller's preferred CPU for movable threads. `next_on` dispatches local
threads by priority and in FIFO order within a priority. An idle CPU checks victim
queues in rotating order and takes the newest movable thread from the victim's
highest eligible priority. Invalid CPU indexes and duplicate entries return errors
without changing the queues.

```mermaid
flowchart TD
    Enqueue[Enqueue runnable thread] --> Select[Resolve assigned or preferred CPU]
    Select --> Ready[Place in that CPU's priority queue]
    Dispatch[Dispatch on CPU] --> Local{Local work available?}
    Local -->|Yes| Front[Take oldest in highest local priority]
    Local -->|No| Scan[Visit other CPUs in rotating order]
    Scan --> Victim{Movable work found?}
    Victim -->|Yes| Back[Take newest in highest eligible priority]
    Victim -->|No| Idle[Return idle]
```

`Runtime` currently uses `RoundRobinScheduler`. Wiring the per-CPU policy into the
kernel requires AP startup, synchronized queue access, and per-CPU switching and
wakeup. See [stage B progress](stages/stage-b-smp.md).

## Growth path

- kernel dispatch through the per-CPU ready queues
- timer-driven preemption
- lock-free wake queues
- async I/O reactors
- user/kernel address-space separation
