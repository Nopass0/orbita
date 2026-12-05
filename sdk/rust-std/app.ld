ENTRY(orb_main)
PHDRS {
    code PT_LOAD FLAGS(5);
    data PT_LOAD FLAGS(6);
}
SECTIONS {
    . = 0x10000000;
    .text : { *(.text .text.*) } :code
    .rodata : { *(.rodata .rodata.*) *(.gcc_except_table*) } :code
    . = ALIGN(0x1000);
    .data : { *(.data .data.*) *(.got .got.*) } :data
    .bss (NOLOAD) : { *(.bss .bss.*) *(COMMON) } :data
    ASSERT(. <= 0x10080000, "application overlaps the Orbita user heap")
    /DISCARD/ : { *(.eh_frame*) *(.note*) *(.comment*) }
}
