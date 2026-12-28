/* Deliberately put code and data at distinct non-page offsets. */
ENTRY(_start)
PHDRS {
    headers PT_LOAD FILEHDR PHDRS FLAGS(4);
    text PT_LOAD FLAGS(5);
    data PT_LOAD FLAGS(6);
    stack PT_GNU_STACK FLAGS(6);
}
SECTIONS {
    . = 0x400000 + SIZEOF_HEADERS;
    .meta : { BYTE(0) } :headers
    . = 0x401025;
    .text : { *(.text*) *(.rodata*) } :text
    . = 0x40302b;
    .data : { *(.data*) } :data
    .bss (NOLOAD) : { *(.bss*) } :data
    /DISCARD/ : { *(.comment*) *(.note*) *(.eh_frame*) }
}
