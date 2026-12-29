/*
 * One-shot Orbita ring-3 reader for x86-64 console commands.
 * Only bounded reads on the immutable stdin, stdout and exit. No writable
 * globals, no dynamic references. The kernel independently checks all
 * returned ranges against the original immutable input.
 *
 * Stack: 64-byte header, up to 64 x 56-byte entries, padding, then a
 * 24-byte reply header followed by at most 48 x 20-byte records.
 * The final 40 bytes are private scratch and never enter the reply.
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
    mov 16(%rsp), %eax
    and $-2, %eax
    cmp $0x003e0002, %eax           /* x86-64 ET_EXEC or ET_DYN. */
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
    xor %r15d, %r15d                /* Optional static TLS template. */
    xor %ebp, %ebp                  /* Optional PIE dynamic table. */
    movq $0, 5080(%rsp)             /* Interpreter offset. */
    movq $0, 5088(%rsp)             /* PHDR row. */
    lea 24(%r13), %rdi
.Lnext:
    mov (%rsi), %eax
    cmp $1, %eax                    /* PT_LOAD */
    je .Lload
    cmp $2, %eax                    /* PT_DYNAMIC */
    je .Ldynamic
    cmp $3, %eax                    /* PT_INTERP */
    je .Linterpreter
    cmp $7, %eax                    /* PT_TLS */
    je .Ltls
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
    jne .Lgnu
    cmpq $0, 5088(%rsp)
    jne .Lbad
    mov %rsi, 5088(%rsp)
    jmp .Ladvance
.Lgnu:
    cmp $0x6474e550, %eax           /* GNU_EH_FRAME */
    je .Ladvance
    cmp $0x6474e552, %eax           /* GNU_RELRO */
    je .Ladvance
    cmp $0x6474e553, %eax           /* GNU_PROPERTY */
    jne .Lbad
    jmp .Ladvance
.Linterpreter:
    /* The linker needs a PIE main with a canonical original PHDR table.
     * The literal name is checked later in this process, never opened. */
    cmpw $3, 16(%rsp)
    jne .Lbad
    cmpq $0, 5080(%rsp)
    jne .Lbad
    cmpl $4, 4(%rsi)
    jne .Lbad
    cmpq $28, 32(%rsi)
    jne .Lbad
    cmpq $28, 40(%rsi)
    jne .Lbad
    cmpq $1, 48(%rsi)
    jne .Lbad
    mov 8(%rsi), %rax
    cmp 16(%rsi), %rax
    jne .Lbad
    imul $56, 12(%r13), %edx
    add $64, %edx
    cmp %rdx, %rax
    jb .Lbad
    cmp $0x100000-28, %rax
    ja .Lbad
    mov %rax, 5080(%rsp)
    jmp .Ladvance
.Ldynamic:
    /* One writable table entirely inside an initialized RW load. A plain
     * ET_DYN without DF_1_PIE is not a standalone executable. */
    cmpw $3, 16(%rsp)
    jne .Lbad
    test %rbp, %rbp
    jnz .Lbad
    cmpl $6, 4(%rsi)
    jne .Lbad
    cmpq $8, 48(%rsi)
    jne .Lbad
    testb $7, 8(%rsi)
    jnz .Lbad
    mov 32(%rsi), %rax
    cmp 40(%rsi), %rax
    jne .Lbad
    cmp $32, %rax
    jb .Lbad
    cmp $3584, %rax
    ja .Lbad
    test $15, %eax
    jnz .Lbad
    mov %rsi, %rbp
    jmp .Lfields
.Ltls:
    /* Only a read-only TLS description for the linked static runtime.
     * Never install a TLS block, thread pointer or mapping from this row. */
    test %r15, %r15
    jnz .Lbad
    cmpl $4, 4(%rsi)
    jne .Lbad
    cmpq $0, 48(%rsi)
    je .Lbad
    cmpq $4096, 48(%rsi)
    ja .Lbad
    cmpq $0, 40(%rsi)
    je .Lbad
    cmpq $0x400000, 40(%rsi)        /* Same bound as the entire image. */
    ja .Lbad
    mov 32(%rsi), %rax
    cmp 40(%rsi), %rax
    ja .Lbad
    mov %rsi, %r15
    jmp .Lfields
.Lload:
    cmp $48, %r14d
    jae .Lbad
.Lfields:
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
    cmp %r15, %rsi
    je .Ladvance
    cmp %rbp, %rsi
    je .Ladvance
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
    test %rbp, %rbp
    jnz .Lpie
    cmpw $2, 16(%rsp)
    jne .Lbad                       /* ET_DYN needs a DYNAMIC table. */
    test %r15, %r15
    jz .Lreply
    jmp .Lheader
.Lpie:
    cmpl $0, 24(%r13)               /* First LOAD begins at relative zero. */
    jne .Lbad
    test %r15, %r15
    cmovz %rbp, %r15
.Lheader:
    /* Static libc reads the program table through AT_PHDR. Require all
     * entries in the first read-only span, starting at file offset zero. */
    cmpl $0, 28(%r13)
    jne .Lbad
    cmpl $4, 40(%r13)
    jne .Lbad
    imul $56, 12(%r13), %eax
    add $64, %eax
    cmp %eax, 32(%r13)
    jb .Lbad
    lea 24(%r13), %rsi
.Lowner:
    /* All fields fit u32. The sums below are performed in u64. Require
     * one actual RW load span, with matching file and virtual deltas and
     * room for every initialized byte and the entire declared TLS extent.
     * The kernel independently checks all LOAD spans against the version. */
    cmpl $6, 16(%rsi)
    jne .Lother
    mov 16(%r15), %rax
    mov (%rsi), %edx
    sub %rdx, %rax
    jb .Lother
    mov 8(%r15), %rcx
    mov 4(%rsi), %edx
    sub %rdx, %rcx
    jb .Lother
    cmp %rax, %rcx
    jne .Lother
    add 32(%r15), %rcx
    mov 8(%rsi), %edx
    cmp %rdx, %rcx
    ja .Lother
    add 40(%r15), %rax
    mov 12(%rsi), %edx
    cmp %rdx, %rax
    jbe .Lowned
.Lother:
    add $20, %rsi
    cmp %rdi, %rsi
    jb .Lowner
    jmp .Lbad
.Lowned:
    test %rbp, %rbp
    jz .Lreply
    cmp %rbp, %r15
    je .Ltable
    mov %rbp, %r15
    lea 24(%r13), %rsi
    jmp .Lowner
.Ltable:
    mov 5080(%rsp), %rax
    test %rax, %rax
    jz .Lmetadata_read
    add $28, %eax
    cmp %eax, 32(%r13)              /* Full interpreter in first R span. */
    jb .Lbad
    mov 5088(%rsp), %rsi
    test %rsi, %rsi
    jz .Lbad
    cmpl $4, 4(%rsi)
    jne .Lbad
    cmpq $64, 8(%rsi)
    jne .Lbad
    cmpq $64, 16(%rsi)
    jne .Lbad
    imul $56, 12(%r13), %eax
    cmp %rax, 32(%rsi)
    jne .Lbad
    cmp %rax, 40(%rsi)
    jne .Lbad
    cmpq $8, 48(%rsi)
    jne .Lbad
.Lmetadata_read:
    /* Both template checks are complete. Reuse the header scratch area.
     * pread64 can only target this single immutable stdin file version. */
    mov %r14d, 16(%r13)
    movl $1, 20(%r13)             /* Relative ranges, kernel-selected base. */
    mov %rdi, %r12
    mov 8(%rbp), %r10
    mov 32(%rbp), %rdx
    imul $56, 12(%r13), %eax
    add $64, %eax
    cmp %rax, %r10
    jb .Lbad
    lea (%r10,%rdx), %rax
    cmp $0x100000, %rax             /* Match the immutable input bound. */
    ja .Lbad
    mov %rsp, %rsi
    xor %edi, %edi
    mov $17, %eax
    syscall
    cmp %rdx, %rax
    jne .Lbad

    /* Reserve the last 512 bytes for 64 tag values. All non-null tags
     * must be unique. Use slots 38..40 for GNU_HASH, FLAGS_1, RELACOUNT. */
    lea 3584(%rsp), %r14
    mov %r14, %rdi
    xor %eax, %eax
    mov $64, %ecx
    rep stosq
    xor %r8d, %r8d
    lea (%rsp,%rdx), %r9
    /* The standalone profile still rejects every import. A separate
     * linked profile requires exactly one dependency and version group.
     * Neither accepts search paths, TEXTREL, FILTER, AUXILIARY or AUDIT. */
    movabs $0x1c35fb03ffc, %r10
    cmpq $0, 5080(%rsp)
    je .Ltag
    movabs $0xfc35fb03ffe, %r10
.Ltag:
    cmp %r9, %rsi
    jae .Lbad                       /* No terminating null. */
    mov (%rsi), %rax
    mov 8(%rsi), %rdx
    add $16, %rsi
    test %rax, %rax
    jz .Lnull
    cmp $37, %rax
    jbe .Lslot
    cmp $0x6ffffef5, %rax
    je .Lgnu_hash
    cmp $0x6ffffffb, %rax
    je .Lflags
    cmp $0x6ffffff0, %rax
    je .Lversym
    cmp $0x6ffffffe, %rax
    je .Lneed
    cmp $0x6fffffff, %rax
    je .Lcount
    cmp $0x6ffffff9, %rax
    jne .Lbad
    mov $40, %eax
    jmp .Lslot
.Lversym:
    mov $41, %eax
    jmp .Lslot
.Lneed:
    mov $42, %eax
    jmp .Lslot
.Lcount:
    mov $43, %eax
    jmp .Lslot
.Lgnu_hash:
    mov $38, %eax
    jmp .Lslot
.Lflags:
    mov $39, %eax
.Lslot:
    bt %rax, %r10
    jnc .Lbad
    bts %rax, %r8
    jc .Lbad
    mov %rdx, (%r14,%rax,8)
    shr $32, %rdx                   /* All values must fit the narrow plan. */
    jnz .Lbad
    jmp .Ltag
.Lnull:
    test %rdx, %rdx
    jnz .Lbad
    cmp %r9, %rsi
    je .Lflags_check
    mov (%rsi), %rdx
    or 8(%rsi), %rdx
    add $16, %rsi
    jmp .Lnull                      /* Only zero padding after DT_NULL. */
.Lflags_check:
    mov 39*8(%r14), %eax
    and $-2, %eax                   /* DF_1_NOW is optional. */
    cmp $0x08000000, %eax           /* DF_1_PIE required. */
    jne .Lbad
    testl $-9, 30*8(%r14)           /* Only DF_BIND_NOW. */
    jnz .Lbad
    mov 21*8(%r14), %eax
    or 24*8(%r14), %eax             /* DEBUG and BIND_NOW carry no data. */
    jnz .Lbad

    /* Fixed-width companion tags. Reject a missing member in either
     * direction, even when an unmatched size field contains zero. */
.macro companion ptr, tag, value
    bt $\ptr, %r8
    jc 1f
    bt $\tag, %r8
    jc .Lbad
    jmp 2f
1:
    cmpl $\value, \tag*8(%r14)
    jne .Lbad
2:
.endm
    companion 6, 11, 24             /* SYMTAB, SYMENT */
    companion 7, 9, 24              /* RELA, RELAENT */
    companion 23, 20, 7             /* JMPREL, PLTREL=RELA */
    bt $40, %r8
    jnc .Lcheck_spans
    imul $24, 40*8(%r14), %rax
    test %rax, %rax
    jz .Lbad
    cmp 8*8(%r14), %rax
    ja .Lbad                        /* RELACOUNT <= RELASZ / 24. */

.Lcheck_spans:
    lea .Lrules(%rip), %r10
.Lrule:
    movzbl (%r10), %ecx
    test %ecx, %ecx
    jz .Lpie_ok
    movzbl 1(%r10), %edx
    bt %rcx, %r8
    setc %al
    test %edx, %edx
    jz .Lsingle
    bt %rdx, %r8
    setc %bl
    cmp %al, %bl
    jne .Lbad                       /* Pointer and length appear together. */
.Lsingle:
    test %al, %al
    jz .Lnext_rule
    mov (%r14,%rcx,8), %rbx
    imul $56, 12(%r13), %eax
    add $64, %eax
    cmp %rax, %rbx
    jb .Lbad                        /* No pointer into the header/table. */
    movzbl 3(%r10), %r11d
    cmp $1, %r11d
    je .Lbyte_span
    cmp $2, %r11d
    jne .Lword
    test $1, %ebx
    jnz .Lbad
    jmp .Lbyte_span
.Lword:
    test $7, %ebx
    jnz .Lbad
.Lbyte_span:
    mov %r11, %r9
    test %edx, %edx
    jz .Lcheck_access
    mov (%r14,%rdx,8), %r9
    test %r9, %r9
    jz .Lbad
    mov %r9, %rax
    xor %edx, %edx
    div %r11
    test %rdx, %rdx
    jnz .Lbad
.Lcheck_access:
    add %rbx, %r9                   /* u32 + u32 in u64. */
    movzbl 2(%r10), %edi
    lea 24(%r13), %rsi
.Lspan:
    cmp %edi, 16(%rsi)
    jne .Lnext_span
    mov (%rsi), %eax
    cmp %rax, %rbx
    jb .Lnext_span
    mov 8(%rsi), %edx
    add %rdx, %rax
    cmp %r9, %rax
    jae .Lnext_rule
.Lnext_span:
    add $20, %rsi
    cmp %r12, %rsi
    jb .Lspan
    jmp .Lbad                       /* Never follow a client pointer. */
.Lnext_rule:
    add $4, %r10
    jmp .Lrule
.Lpie_ok:
    mov 5080(%rsp), %r10
    test %r10, %r10
    jz .Lstandalone
    /* DT_NEEDED, STRTAB, SYMTAB, VERSYM, VERNEED, VERNEEDNUM.
     * All pointers used for these positional reads must be relative
     * offsets into the file-backed first read-only load. */
    movabs $0xe0000000062, %rax
    and %r8, %rax
    movabs $0xe0000000062, %rcx
    cmp %rcx, %rax
    jne .Lbad
    cmpq $1, 43*8(%r14)
    jne .Lbad
    mov 32(%r13), %r15d
    mov 5*8(%r14), %rax
    add 10*8(%r14), %rax
    cmp %r15, %rax
    ja .Lbad
    mov 1*8(%r14), %rax
    add $10, %rax
    cmp 10*8(%r14), %rax
    ja .Lbad
    mov 42*8(%r14), %rax
    add $16, %rax
    cmp %r15, %rax
    ja .Lbad
.macro metadata
    mov %rsp, %rsi
    xor %edi, %edi
    mov $17, %eax
    syscall
    cmp %rdx, %rax
    jne .Lbad
.endm
    mov $28, %edx
    metadata
    lea .Lpath(%rip), %rdi
    mov $28, %ecx
    repe cmpsb
    jne .Lbad
    mov 5*8(%r14), %r10
    add 1*8(%r14), %r10
    mov $10, %edx
    metadata
    lea .Llibc(%rip), %rdi
    mov $10, %ecx
    repe cmpsb
    jne .Lbad

    /* Only one version group for that exact string table entry.
     * Every auxiliary row is contiguous and belongs to this version.
     * ld-orbita performs the symbol and version matches in user mode. */
    mov 42*8(%r14), %r10
    mov $16, %edx
    metadata
    cmpw $1, (%rsp)
    jne .Lbad
    mov 4(%rsp), %eax
    cmp 1*8(%r14), %eax
    jne .Lbad
    cmpq $16, 8(%rsp)              /* vn_aux=16, vn_next=0 */
    jne .Lbad
    movzwl 2(%rsp), %edx
    lea -1(%rdx), %eax
    cmp $63, %eax
    ja .Lbad
    shl $4, %edx
    add $16, %r10
    lea (%r10,%rdx), %rax
    cmp %r15, %rax
    ja .Lbad
    metadata
.Lversion:
    mov 8(%rsi), %eax
    cmp 10*8(%r14), %eax
    jae .Lbad
    sub $16, %edx
    jz .Lend_versions
    cmpl $16, 12(%rsi)
    jne .Lbad
    add $16, %rsi
    jmp .Lversion
.Lend_versions:
    cmpl $0, 12(%rsi)
    jne .Lbad
    movl $2, 20(%r13)              /* Linked, never direct entry. */
.Lstandalone:
    mov %r12, %rdi
    jmp .Lsend
.Lpath:
    .asciz "/lib64/ld-linux-x86-64.so.2"
.Llibc:
    .asciz "libc.so.6"
.Lrules:
    /* Pointer slot, optional size slot, required load flags, entry size. */
    .byte  3,  0, 6, 24            /* PLTGOT */
    .byte  4,  0, 4,  8            /* HASH */
    .byte  5, 10, 4,  1            /* STRTAB */
    .byte  6,  0, 4, 24            /* SYMTAB */
    .byte  7,  8, 4, 24            /* RELA */
    .byte 12,  0, 5,  1            /* INIT */
    .byte 13,  0, 5,  1            /* FINI */
    .byte 23,  2, 4, 24            /* JMPREL */
    .byte 25, 27, 6,  8            /* INIT_ARRAY */
    .byte 26, 28, 6,  8            /* FINI_ARRAY */
    .byte 32, 33, 6,  8            /* PREINIT_ARRAY */
    .byte 38,  0, 4, 16            /* GNU_HASH */
    .byte 41,  0, 4,  2            /* VERSYM */
    .byte 42,  0, 4, 16            /* VERNEED */
    .byte  0,  0, 0,  0
.Lreply:
    mov %r14d, 16(%r13)
    movl $0, 20(%r13)
.Lsend:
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
