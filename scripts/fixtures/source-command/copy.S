/*
 * Static x86-64 copy INPUT NEW_OUTPUT, with no runtime and no imports.
 * Refuse to follow the final symlink or overwrite an existing file.
 * Exit 2 for usage, 3 for input, 4 for EEXIST, 5 for I/O, 6 for a bad load.
 */
.section .text
.global _start
.type _start,@function
_start:
    cmpq $3, (%rsp)
    jne .Lusage
    cmpl $0x41627019, .Ltag(%rip)
    jne .Llayout
    lea .Lbuffer(%rip), %rdi
    xor %eax, %eax
    mov $4096, %ecx
    cld
    repe scasb
    jne .Llayout

    mov $2, %eax
    mov 16(%rsp), %rdi
    mov $0x20000, %esi             /* O_RDONLY | O_NOFOLLOW */
    xor %edx, %edx
    syscall
    test %rax, %rax
    js .Linput
    mov %eax, %r12d
    mov $2, %eax
    mov 24(%rsp), %rdi
    mov $0x200c1, %esi             /* O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW */
    mov $0600, %edx
    syscall
    cmp $-17, %rax
    je .Lexists
    test %rax, %rax
    js .Lio
    mov %eax, %r13d
.Lread:
    xor %eax, %eax
    mov %r12d, %edi
    lea .Lbuffer(%rip), %rsi
    mov $4096, %edx
    syscall
    cmp $-4, %rax
    je .Lread
    test %rax, %rax
    js .Lio
    jz .Ldone
    mov %rax, %rdx
.Lwrite:
    mov $1, %eax
    mov %r13d, %edi
    syscall
    cmp $-4, %rax
    je .Lwrite
    test %rax, %rax
    jle .Lio
    add %rax, %rsi
    sub %rax, %rdx
    jnz .Lwrite
    jmp .Lread
.Ldone:
    mov $3, %eax
    mov %r13d, %edi
    syscall
    test %rax, %rax
    js .Lio
    mov $3, %eax
    mov %r12d, %edi
    syscall
    test %rax, %rax
    js .Lio
    mov $1, %eax
    mov $1, %edi
    lea .Lmessage(%rip), %rsi
    mov $7, %edx
    syscall
    cmp $7, %rax
    jne .Lio
    xor %edi, %edi
    jmp .Lexit
.Lusage:
    mov $2, %edi
    jmp .Lexit
.Linput:
    mov $3, %edi
    jmp .Lexit
.Lexists:
    mov $3, %eax
    mov %r12d, %edi
    syscall
    mov $4, %edi
    jmp .Lexit
.Lio:
    mov $5, %edi
    jmp .Lexit
.Llayout:
    mov $6, %edi
.Lexit:
    mov $60, %eax
    syscall
    ud2
.Lmessage:
    .ascii "Copied\n"
.size _start,.-_start

.section .data
.Ltag:
    .long 0x41627019
.section .bss
.Lbuffer:
    .skip 4096
.section .note.GNU-stack,"",@progbits
