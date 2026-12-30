/* Classic Orbita SDK. Link with --oformat=binary to write ORBIMG v1.
   Two descriptors, a page-aligned data region and a zero-filled BSS.
   Keep the same layout with GNU ld and rust-lld, including data-free apps. */
ENTRY(orb_main)
SECTIONS {
    .orbita_header 0x0fffffd0 : {
        LONG(0x4942524f) LONG(0x0101474d)
        LONG(orb_main - 0x10000000) LONG(2)
        LONG(0) LONG(__orb_code_bytes) LONG(__orb_code_bytes) LONG(5)
        LONG(ADDR(.data) - 0x10000000) LONG(SIZEOF(.data))
        LONG(__orb_bss_end - ADDR(.data)) LONG(6)
    }
    .text 0x10000000 : { *(.text .text.*) }
    .rodata : { *(.rodata .rodata.*) *(.gcc_except_table*) }
    ASSERT(orb_main >= ADDR(.text) && orb_main < ADDR(.text) + SIZEOF(.text),
           "orb_main must point into initialized instructions")
    . = ALIGN(0x1000);
    .data : {
        __init_array_start = .;
        KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.*)))
        KEEP(*(.init_array))
        __init_array_end = .;
        __orb_fini_start = .;
        KEEP(*(SORT_BY_INIT_PRIORITY(.fini_array.*)))
        KEEP(*(.fini_array))
        __orb_fini_end = .;
        *(.data .data.*) *(.got .got.*)
        /* The trailing byte also forces PROGBITS for a BSS-only program. */
        BYTE(0)
    }
    __orb_code_bytes = ADDR(.data) - 0x10000000;
    .bss (NOLOAD) : { *(.bss .bss.*) *(COMMON) }
    __orb_bss_end = .;
    ASSERT(__orb_bss_end <= 0x10080000, "classic image overlaps the heap")
    /DISCARD/ : { *(.eh_frame*) *(.note*) *(.comment*) }
}
