/*
 * One-shot Orbita ring-3 reader for fixed static x86-64 commands.
 * Only stdin, stdout and exit. No pathname or client code, no writable
 * globals, no dynamic references. The kernel independently checks all
 * returned ranges against the original immutable input.
 *
 * Stack: 64-byte header, up to 64 x 56-byte entries, padding, then a
 * 24-byte reply header followed by at most 48 x 20-byte records.
 */
.section .text
.global _start
.type _start,@function
_start:
    sub $5120, %rsp
    xor %eax, %eax
    xor %edi, %edi
    mov %rsp, %rsi
    mov $64, %edx
    syscall
    cmp $64, %rax
    jne .Lbad

    cmpl $0x464c457f, (%rsp)
    jne .Lbad
    cmpw $0x0102, 4(%rsp)
    jne .Lbad
    cmpb $1, 6(%rsp)
    jne .Lbad
    movzbl 7(%rsp), %eax
    test %eax, %eax
    jz .Labi
    cmp $3, %eax
    jne .Lbad
.Labi:
    cmpq $0, 8(%rsp)
    jne .Lbad
    cmpl $0x003e0002, 16(%rsp)
    jne .Lbad
    cmpl $1, 20(%rsp)
    jne .Lbad
    cmpl $0, 28(%rsp)
    jne .Lbad
    cmpq $64, 32(%rsp)
    jne .Lbad
    cmpl $0, 48(%rsp)
    jne .Lbad
    cmpl $0x00380040, 52(%rsp)
    jne .Lbad
    movzwl 56(%rsp), %r12d
    lea -1(%r12), %eax
    cmp $63, %eax
    ja .Lbad
    imul $56, %r12d, %edx
    lea 64(%rsp), %rsi
    xor %eax, %eax
    xor %edi, %edi
    syscall
    cmp %rdx, %rax
    jne .Lbad

    lea 4096(%rsp), %r13
    movabs $0x0101474e5242524f, %rax  /* ORBRNG, version 1, arch 1 */
    mov %rax, (%r13)
    mov 24(%rsp), %eax
    mov %eax, 8(%r13)
    mov %r12d, 12(%r13)
    xor %r14d, %r14d
    lea 24(%r13), %rdi
.Lnext:
    mov (%rsi), %eax
    cmp $1, %eax                    /* PT_LOAD */
    je .Lload
    cmp $0x6474e551, %eax           /* PT_GNU_STACK */
    jne .Lmetadata
    testb $1, 4(%rsi)
    jnz .Lbad
    jmp .Ladvance
.Lmetadata:
    test %eax, %eax                 /* NULL */
    jz .Ladvance
    cmp $4, %eax                    /* NOTE */
    je .Ladvance
    cmp $6, %eax                    /* PHDR */
    je .Ladvance
    cmp $0x6474e550, %eax           /* GNU_EH_FRAME */
    je .Ladvance
    cmp $0x6474e552, %eax           /* GNU_RELRO */
    je .Ladvance
    cmp $0x6474e553, %eax           /* GNU_PROPERTY */
    jne .Lbad                       /* Includes INTERP, DYNAMIC and TLS. */
    jmp .Ladvance
.Lload:
    cmp $48, %r14d
    jae .Lbad
    mov 12(%rsi), %eax
    or 20(%rsi), %eax
    or 36(%rsi), %eax
    or 44(%rsi), %eax
    jnz .Lbad                       /* No truncation to Orbita u32 fields. */
    mov 48(%rsi), %rax
    cmp $0x200000, %rax
    ja .Lbad
    test %rax, %rax
    jz .Lrecord
    lea -1(%rax), %rdx
    test %rax, %rdx
    jnz .Lbad
    mov 16(%rsi), %rax
    sub 8(%rsi), %rax
    test %rax, %rdx
    jnz .Lbad
.Lrecord:
    mov 16(%rsi), %eax
    mov %eax, (%rdi)
    mov 8(%rsi), %eax
    mov %eax, 4(%rdi)
    mov 32(%rsi), %eax
    mov %eax, 8(%rdi)
    mov 40(%rsi), %eax
    mov %eax, 12(%rdi)
    mov 4(%rsi), %eax
    mov %eax, 16(%rdi)
    add $20, %rdi
    inc %r14d
.Ladvance:
    add $56, %rsi
    dec %r12d
    jnz .Lnext
    test %r14d, %r14d
    jz .Lbad
    mov %r14d, 16(%r13)
    movl $0, 20(%r13)
    mov %rdi, %rdx
    sub %r13, %rdx
    mov %r13, %rsi
    mov $1, %edi
    mov $1, %eax
    syscall
    cmp %rdx, %rax
    jne .Lbad
    xor %edi, %edi
    jmp .Lexit
.Lbad:
    mov $126, %edi
.Lexit:
    mov $60, %eax
    syscall
    ud2
.size _start,.-_start
.section .note.GNU-stack,"",@progbits
