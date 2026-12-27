/* QEMU virt, RAM base + 512 KiB. The early level-2 translation table
 * separates RX, RO/NX, RW/NX, and the stack guard using 2 MiB blocks. */
OUTPUT_ARCH(aarch64)
ENTRY(_start)
SECTIONS
{
    . = 0x40080000;
    __image = .;
    .text : {
        KEEP(*(.text.head))
        KEEP(*(.text.vectors))
        /* The EL0 vector's conditional branches back to fault span +/-1 MiB.
         * Keep the exception path together even when LTO reorders functions. */
        KEEP(*(.text.activity))
        *(.text .text.*)
    }
    . = ALIGN(2M);
    __ro = .;
    .rodata : { *(.rodata .rodata.*) *(.srodata .srodata.*) }
    . = ALIGN(2M);
    __rw = .;
    .data : {
        *(.data .data.*) *(.sdata .sdata.*) *(.got .got.*)
        /* Keep the page boundary when using rust-objcopy -O binary. */
        LONG(0x4f524254)
    }
    .bss (NOLOAD) : ALIGN(4096) {
        __zero = .;
        *(.bss .bss.*) *(.sbss .sbss.*) *(COMMON)
        . = ALIGN(4096);
        __l1 = .;
        . += 4096;
        __l2 = .;
        . += 4096;
        __zero_end = .;
    }
    . = ALIGN(2M);
    __guard = .;
    .stack (NOLOAD) : {
        /* Cores 1..3 each have an unmapped 2 MiB guard and a separate
           2 MiB stack. The primary stack is above all three. */
        . += 12M;
        __main_guard = .;
        . += 2M; /* unmapped guard page */
        . += 8M;
        __stack_top = .;
    }
    __image_size = ABSOLUTE(. - __image);
    ASSERT(__stack_top < 0x48000000, "Image and stack overlap the DTB window")
    /DISCARD/ : { *(.eh_frame*) *(.comment*) *(.note*) }
}
