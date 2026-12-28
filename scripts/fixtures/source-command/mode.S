/*
 * Test disk only. The home-file fixture has no execute bit on restore.
 * Change its owner mode once, without opening or touching its contents.
 */
.section .text
.global _start
.type _start,@function
_start:
    mov $90, %eax
    lea .Lname(%rip), %rdi
    mov $0700, %esi
    syscall
    xor %edi, %edi
    test %rax, %rax
    setne %dil
    mov $60, %eax
    syscall
    ud2
.Lname:
    .asciz "/home/user/old"
.size _start,.-_start
.section .note.GNU-stack,"",@progbits
