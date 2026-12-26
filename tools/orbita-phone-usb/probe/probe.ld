/* A private QEMU RAM exercise. There are no device mappings. */
ENTRY(_start)
SECTIONS {
    . = 0x80080000;
    .text : { KEEP(*(.text.boot)) *(.text .text.*) }
    .rodata : { *(.rodata .rodata.*) }
    .data : { *(.data .data.* .got .got.*) }
    .bss (NOLOAD) : { *(.bss .bss.* COMMON) }
    ASSERT(. <= 0x80090000, "probe overlaps mailbox")
    ASSERT(__qemu == 0x80080100, "QEMU shim moved")
    . = 0x80090000;
    .mailbox (NOLOAD) : { KEEP(*(.mailbox)) }
    ASSERT(. <= 0x80091000, "mailbox too large")
    . = 0x80091000;
    .stack (NOLOAD) : { . += 0x10000; }
    __stack = .;
    __extent = . - _start;
    /DISCARD/ : { *(.comment .note* .eh_frame* .ARM.exidx*) }
}
