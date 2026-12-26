ENTRY(_start)
PHDRS { text PT_LOAD FLAGS(5); data PT_LOAD FLAGS(6); }
SECTIONS {
  . = 0x10000000;
  .text : { KEEP(*(.text._start)) *(.text .text.*) } :text
  .rodata : { *(.rodata .rodata.*) *(.gcc_except_table*) *(.eh_frame*) } :text
  . = ALIGN(4096);
  .data : { *(.data .data.*) *(.data.rel.ro*) *(.got .got.*) } :data
  .bss (NOLOAD) : { *(.bss .bss.*) *(COMMON) } :data
  /DISCARD/ : { *(.note*) *(.comment*) }
}
