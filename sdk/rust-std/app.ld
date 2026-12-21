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
    .rodata : { *(.rodata .rodata.*) *(.gcc_except_table*) } :code
    . = ALIGN(0x1000);
    .data : { *(.data .data.*) *(.got .got.*) } :data
    .bss (NOLOAD) : { *(.bss .bss.*) *(COMMON) } :data
    ASSERT(. <= 0x10300000, "application overlaps the Orbita std heap")
    .orbita_heap 0x10300000 (NOLOAD) : {
        __orb_heap_start = .;
        . += 0x400000;
        . += DEFINED(__orb_large_heap) ? 0x800000 : 0;
        __orb_heap_end = .;
    } :heap
    /DISCARD/ : { *(.eh_frame*) *(.note*) *(.comment*) }
}
