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

`PerCpuRuntime` connects these queues to the thread registry for cooperative
execution. `register_thread_on` validates affinity before admission. A caller
uses `step_on` to select work for a logical CPU and run one entry call on its
own stack. Yielded work returns to the dispatching CPU's queue. Blocked work
waits for `wake_on`, which checks placement before changing state.
On platforms that unwind panics, an unwinding entry leaves a `Panicked`
record and propagates the panic to the caller.

```mermaid
stateDiagram-v2
    [*] --> Ready: register_thread_on
    Ready --> Running: step_on
    Running --> Ready: Yield
    Running --> Blocked: Blocked
    Blocked --> Ready: wake_on
    Running --> Finished: Finished
    Running --> Panicked: unwind
```

The existing `Runtime` keeps its single-CPU policy. The new runtime uses
exclusive mutable access and cooperative entry calls. Kernel AP startup,
cross-CPU wakeups, independent stacks and preemption still require hardware
integration. See [stage B progress](stages/stage-b-smp.md).

## Local APIC timer preparation

Boot diagnostics report x2APIC capability from CPUID and the active mode
from IA32_APIC_BASE. Timer setup masks delivery before programming the divider
and initial count. It uses the MMIO register bank in xAPIC mode and the
MSR register bank in x2APIC mode. A disabled controller, an absent xAPIC
MMIO base, or a reserved interrupt vector leaves the timer unconfigured.

```mermaid
flowchart LR
    Probe[Read CPUID and IA32_APIC_BASE] --> Mode{Enabled APIC mode}
    Mode -->|xAPIC| Mmio[Use MMIO register bank]
    Mode -->|x2APIC| Msr[Use MSR register bank]
    Mode -->|Unavailable| Skip[Skip timer setup]
    Mmio --> Mask[Mask one-shot timer]
    Msr --> Mask
    Mask --> Counter[Program divider and initial count]
```

The timer is prepared on the bootstrap CPU and stays masked. The optional
`smp=on` path still requires xAPIC MMIO for startup IPIs. Timer-driven
preemption and startup of APs in x2APIC mode remain separate steps.

## Growth path

- kernel dispatch through the per-CPU ready queues
- timer-driven preemption
- lock-free wake queues
- async I/O reactors
- user/kernel address-space separation
