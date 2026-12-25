ENTRY(orb_main)
PHDRS {
    code PT_LOAD FLAGS(5);
    data PT_LOAD FLAGS(6);
    heap PT_LOAD FLAGS(6);
}
SECTIONS {
    . = 0x10000000;
    .text : {
        /* C runtime operations, including the scheduler itself, complete atomically
           with respect to user thread preemption on the application CPU. */
        *.orbita-sdk.o(.text .text.*)
        __orb_preempt_start = .;
        *(.text .text.*)
        __orb_preempt_end = .;
    } :code
    /* The kernel rejects an upcall handler inside its own interruptible
       range. Reject broken object placement at link time as well. */
    ASSERT(orb_thread_quantum < __orb_preempt_start &&
           orb_switch < __orb_preempt_start && thrd_yield < __orb_preempt_start,
           "timer handler and scheduler must be outside the preemptible range")
    .rodata : { *(.rodata .rodata.*) *(.gcc_except_table*) } :code
    . = ALIGN(0x1000);
    .data : { *(.data .data.*) *(.got .got.*) } :data
    .bss (NOLOAD) : { *(.bss .bss.*) *(COMMON) } :data
    /* Keep the legacy layout for small applications. For larger ones
       move the initial heap after *all* data and BSS. The grow syscall
       supplies additional private pages outside the 16 MiB window. */
    __orb_heap_position = MAX(0x10300000, ALIGN(., 0x100000));
    ASSERT(__orb_heap_position <= 0x10e00000, "initial image leaves less than 1 MiB of heap")
    .orbita_heap __orb_heap_position (NOLOAD) : {
        __orb_heap_start = .;
        . += (__orb_heap_position <= 0x10300000 && !DEFINED(__orb_large_heap)) ?
             0x400000 : MAX(0x100000, 0x10f00000 - __orb_heap_position);
        __orb_heap_end = .;
    } :heap
    /DISCARD/ : { *(.eh_frame*) *(.note*) *(.comment*) }
}
