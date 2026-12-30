/* Direct ORBIMG v1 for the Orbita x86-64 SDK. Link with --oformat=binary.
   A 64-byte header precedes the first instruction. Count the zero fill
   up to the RX/RW page boundary. BSS and heap consume no file bytes. */
ENTRY(orb_main)
SECTIONS {
    .orbita_header 0x0fffffc0 : {
        LONG(0x4942524f) LONG(0x0101474d)  /* ORBIMG, version 1, x86-64 */
        LONG(orb_main - 0x10000000) LONG(3)
        LONG(0) LONG(__orb_code_bytes) LONG(__orb_code_bytes) LONG(5)
        LONG(ADDR(.data) - 0x10000000) LONG(SIZEOF(.data))
        LONG(__orb_bss_end - ADDR(.data)) LONG(6)
        LONG(__orb_heap_position - 0x10000000) LONG(0)
        LONG(SIZEOF(.orbita_heap)) LONG(6)
    }
    .text 0x10000000 : {
        /* The C runtime and scheduler cannot preempt themselves. */
        *.orbita-sdk.o(.text .text.*)
        __orb_preempt_start = .;
        *(.text .text.*)
        __orb_preempt_end = .;
    }
    ASSERT(orb_thread_quantum < __orb_preempt_start &&
           orb_switch < __orb_preempt_start && thrd_yield < __orb_preempt_start,
           "timer handler and scheduler must be outside the preemptible range")
    .rodata : {
        *(.rodata .rodata.*) *(.gcc_except_table*)
    }
    ASSERT(orb_main >= ADDR(.text) && orb_main < ADDR(.text) + SIZEOF(.text),
           "orb_main must point into initialized instructions")
    . = ALIGN(0x1000);
    .data : {
        __orb_data_start = .;
        *(.data .data.*) *(.got .got.*)
        /* Empty programs still need a valid descriptor. Do not move
           any BSS symbol when there are already initialized bytes. */
        . = MAX(., __orb_data_start + 1);
    }
    __orb_code_bytes = ADDR(.data) - 0x10000000;
    .bss (NOLOAD) : { *(.bss .bss.*) *(COMMON) }
    __orb_bss_end = .;
    /* Keep the classic 4 MiB heap for small tools. Large applications
       use the free space after BSS up to the reserved stack. */
    __orb_heap_position = MAX(0x10300000, ALIGN(., 0x100000));
    ASSERT(__orb_heap_position <= 0x10e00000, "initial image leaves less than 1 MiB of heap")
    .orbita_heap __orb_heap_position (NOLOAD) : {
        __orb_heap_start = .;
        . += (__orb_heap_position <= 0x10300000 && !DEFINED(__orb_large_heap)) ?
             0x400000 : MAX(0x100000, 0x10f00000 - __orb_heap_position);
        __orb_heap_end = .;
    }
    /DISCARD/ : { *(.eh_frame*) *(.note*) *(.comment*) }
}
