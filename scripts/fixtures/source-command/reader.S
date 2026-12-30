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
/* A separate desktop reader is identified by its pin and first syscall.
 * The default build retains the original console reader. */
.ifdef ORBITA_DESKTOP
    .equ file_bound, 320 << 20
    .equ count_slot, 59
.ifdef ORBITA_ORIGIN
    .equ catalog_size, 39
.else
    .equ catalog_size, 37
.endif
    /* Up to 5 LOADs. NEEDED occupies private slots after the
     * largest reply (4096 + 24 + 5*20 + 8 = 4228), never its bytes. */
    .equ needed_slot, 81            /* rsp+4232..rsp+4528. */
.else
    .equ file_bound, 1 << 20
    .equ count_slot, 60
    .equ catalog_size, 16
    .equ needed_slot, 44
.endif
/* Keep the extra checks inside a single executable desktop page.
 * Local branches target the same refusal. Compact aliases add no code. */
.macro reject name
.ifdef ORBITA_DESKTOP
    jmp 9f
\name:
    jmp .Lbad
9:
.else
    .set \name, .Lbad
.endif
.endm
.section .text
.global _start
.type _start,@function
_start:
    sub $5120, %rsp
    xor %eax, %eax
    xor %edi, %edi
    mov %rsp, %rsi
.ifdef ORBITA_DESKTOP
    mov $16, %edx
    syscall
    cmp $16, %rax
    jne .LbadHeader
    xor %eax, %eax
    lea 16(%rsp), %rsi
    mov $48, %edx
    syscall
    cmp $48, %rax
.else
    mov $64, %edx
    syscall
    cmp $64, %rax
.endif
    jne .LbadHeader

    cmpl $0x464c457f, (%rsp)
    jne .LbadHeader
    cmpw $0x0102, 4(%rsp)
    jne .LbadHeader
    cmpb $1, 6(%rsp)
    jne .LbadHeader
    movzbl 7(%rsp), %eax
    test %eax, %eax
    jz .Labi
    cmp $3, %eax
    jne .LbadHeader
.Labi:
    reject .LbadHeader
    cmpq $0, 8(%rsp)
    jne .LbadHeader
    mov 16(%rsp), %eax
.ifdef ORBITA_DESKTOP
    cmp $0x003e0003, %eax           /* Linked x86-64 PIE only. */
.else
    and $-2, %eax
    cmp $0x003e0002, %eax           /* x86-64 ET_EXEC or ET_DYN. */
.endif
    jne .LbadHeader
    cmpl $1, 20(%rsp)
    jne .LbadHeader
    cmpl $0, 28(%rsp)
    jne .LbadHeader
    cmpq $64, 32(%rsp)
    jne .LbadHeader
    cmpl $0, 48(%rsp)
    jne .LbadHeader
    cmpl $0x00380040, 52(%rsp)
    jne .LbadHeader
    movzwl 56(%rsp), %r12d
    lea -1(%r12), %eax
    cmp $63, %eax
    ja .LbadHeader
    imul $56, %r12d, %edx
    lea 64(%rsp), %rsi
    xor %eax, %eax
    xor %edi, %edi
    syscall
    cmp %rdx, %rax
    jne .LbadHeader

    lea 4096(%rsp), %r13
    movabs $0x0101474e5242524f, %rax  /* ORBRNG, version 1, arch 1 */
    mov %rax, (%r13)
    mov 24(%rsp), %eax
    mov %eax, 8(%r13)
    mov %r12d, 12(%r13)
    xor %r14d, %r14d
    xor %r15d, %r15d                /* Optional static TLS template. */
    xor %ebp, %ebp                  /* Optional PIE dynamic table. */
.ifndef ORBITA_DESKTOP
    movb $0, 5096(%rsp)             /* Last LOAD owns a control table. */
.endif
    movq $0, 5080(%rsp)             /* Interpreter offset. */
    movq $0, 5088(%rsp)             /* PHDR row. */
.ifdef ORBITA_DESKTOP
    movq $0, 5096(%rsp)             /* Exactly one explicit RW stack. */
.endif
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
.ifdef ORBITA_DESKTOP
    cmpl $6, 4(%rsi)
    jne .Lbad
    incq 5096(%rsp)
.else
    testb $1, 4(%rsi)
    jnz .Lbad
.endif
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
    jne .LbadField
    cmpq $0, 5080(%rsp)
    jne .LbadField
    cmpl $4, 4(%rsi)
    jne .LbadField
    cmpq $28, 32(%rsi)
    jne .LbadField
    cmpq $28, 40(%rsi)
    jne .LbadField
    reject .LbadField
    cmpq $1, 48(%rsi)
    jne .LbadField
    mov 8(%rsi), %rax
    mov 16(%rsi), %rdx
    mov %rdx, 5104(%rsp)            /* Check the owner once LOADs are known. */
    imul $56, 12(%r13), %edx
    add $64, %edx
    cmp %rdx, %rax
    jb .LbadField
    cmp $file_bound-28, %rax
    ja .LbadField
    mov %rax, 5080(%rsp)
    jmp .Ladvance
.Ldynamic:
    /* One writable table entirely inside an initialized RW load. A plain
     * ET_DYN without DF_1_PIE is not a standalone executable. */
    cmpw $3, 16(%rsp)
    jne .LbadField
    test %rbp, %rbp
    jnz .LbadField
    cmpl $6, 4(%rsi)
    jne .LbadField
    cmpq $8, 48(%rsi)
    jne .LbadField
    testb $7, 8(%rsi)
    jnz .LbadField
    mov 32(%rsi), %rax
    cmp 40(%rsi), %rax
    jne .LbadField
    cmp $32, %rax
    jb .LbadField
    cmp $3584, %rax
    ja .LbadField
    test $15, %eax
    jnz .LbadField
    mov %rsi, %rbp
    jmp .Lfields
.Ltls:
    /* Only a read-only TLS description for the linked static runtime.
     * Never install a TLS block, thread pointer or mapping from this row. */
    test %r15, %r15
    jnz .LbadWidth
    cmpl $4, 4(%rsi)
    jne .LbadWidth
    cmpq $0, 48(%rsi)
    je .LbadWidth
    cmpq $4096, 48(%rsi)
    ja .LbadWidth
    cmpq $0, 40(%rsi)
    je .LbadWidth
    cmpq $0x400000, 40(%rsi)        /* Same bound as the entire image. */
    ja .LbadWidth
    mov 32(%rsi), %rax
    cmp 40(%rsi), %rax
    ja .LbadWidth
    mov %rsi, %r15
    jmp .Lfields
.Lload:
    cmp $48, %r14d
    jae .LbadWidth
.Lfields:
    reject .LbadWidth
    mov 12(%rsi), %eax
    or 20(%rsi), %eax
    or 36(%rsi), %eax
    or 44(%rsi), %eax
    jnz .LbadWidth                       /* No truncation to Orbita u32 fields. */
    mov 48(%rsi), %rax
    cmp $0x200000, %rax
    ja .LbadWidth
    test %rax, %rax
    jz .Lrecord
    lea -1(%rax), %rdx
    test %rax, %rdx
    jnz .LbadWidth
    mov 16(%rsi), %rax
    sub 8(%rsi), %rax
    test %rax, %rdx
    jnz .LbadWidth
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
.ifdef ORBITA_DESKTOP
    /* RX/R/RW or R/RX/RW/RW. A fifth RW holds only the relocated
     * symbols and interpreter. The gate independently checks ranges. */
    cmpq $1, 5096(%rsp)
    jne .LbadShape
    cmpq $0, 5080(%rsp)
    je .LbadShape
    test %rbp, %rbp
    jz .LbadShape
    cmpl $6, 80(%r13)
    jne .LbadShape
    reject .LbadShape
.ifdef ORBITA_ORIGIN
    /* Separate reply, never produced by a normal desktop reader. */
    cmp $4, %r14d
    jne .LbadShape
.else
    lea 44(%r13), %r11
    cmp $3, %r14d
    je .Lthree
    cmp $4, %r14d
    je .Lfour
    cmp $5, %r14d
    jne .LbadShape
    cmpl $13, 12(%r13)
    jne .LbadShape
    cmpl $6, 120(%r13)
    jne .LbadShape
    mov 112(%r13), %eax
    cmp $5128, %eax                 /* 211 symbols + 64 literal bytes. */
    jne .LbadShape
    testl $4095, 108(%r13)
    jnz .LbadShape
    testl $4095, 104(%r13)
    jnz .LbadShape
    cmp 116(%r13), %eax             /* No zero fill in the metadata load. */
    jne .LbadShape
.Lfour:
.endif
    cmpl $6, 100(%r13)
    jne .LbadShape
    cmpl $5, 60(%r13)
    jne .LbadShape
    lea 24(%r13), %r11
.ifndef ORBITA_ORIGIN
    jmp .Lreadable
.Lthree:
    cmpl $5, 40(%r13)
    jne .LbadShape
.Lreadable:
.endif
    cmpl $4, 16(%r11)
    jne .LbadShape
    mov (%r11), %eax
    cmp 4(%r11), %eax               /* Read-only metadata has no bias. */
    jne .LbadShape
.else
    test %r14d, %r14d
    jz .Lbad
.endif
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
.ifndef ORBITA_DESKTOP
    cmpl $4, 40(%r13)
    jne .Lbad
.endif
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
.ifdef ORBITA_DESKTOP
    jmp .Lbad
.else
    /* A linked PIE can reserve .tbss in a gap. With no initial bytes
     * the linker only allocates per-thread zeroes. Do not infer a LOAD
     * or read a byte here. Both coordinates must precede the final
     * span (it may contain moved symbols). The dynamic table always
     * has a nonempty template and still needs a complete RW owner. */
    test %rbp, %rbp
    jz .Lbad
    cmpq $0, 32(%r15)
    jne .Lbad
    mov 16(%r15), %rax
    add 40(%r15), %rax
    mov -20(%rdi), %edx
    cmp %rdx, %rax
    ja .Lbad
    mov -16(%rdi), %edx
    cmp 8(%r15), %rdx
    jb .Lbad
    jmp .Ldynamic_owner
.endif
.Lowned:
.ifdef ORBITA_DESKTOP
    lea 64(%r13), %rax              /* TLS and DYNAMIC belong to first RW. */
    cmp %rsi, %rax
    jne .Lbad
.else
    lea 20(%rsi), %rax
    cmp %rdi, %rax
    jne 1f
    movb $1, 5096(%rsp)             /* DYNAMIC or TLS in final LOAD. */
1:
.endif
    test %rbp, %rbp
    jz .Lreply
    cmp %rbp, %r15
    je .Ltable
.Ldynamic_owner:
    mov %rbp, %r15
    lea 24(%r13), %rsi
    jmp .Lowner
.Ltable:
    mov 5080(%rsp), %rax
    test %rax, %rax
    jz .Lmetadata_read
.ifdef ORBITA_DESKTOP
    mov 4(%r11), %edx
    mov 8(%r11), %r15d
    add %rdx, %r15                  /* End of the selected R load. */
    mov 5104(%rsp), %rcx
    cmp $5, %r14d
    je .Ltrailing_path
    cmp %rax, %rcx                  /* Ordinary PT_INTERP has no bias. */
    jne .LbadPath
    cmp %rdx, %rax
    jb .LbadPath
    add $28, %rax
    cmp %rax, %r15                  /* Full interpreter in this load. */
    jmp .Lpath_bound
.Ltrailing_path:
    /* Dedicated final load: 24*n symbols and a 64-byte suffix.
     * Require the same nonnegative delta in both coordinates. */
    sub 108(%r13), %eax
    jb .LbadPath
    mov 104(%r13), %edx
    sub %rdx, %rcx
    cmp %rcx, %rax
    jne .LbadPath
    add $64, %eax                   /* File offset already bounded below 320 MiB. */
    cmp 112(%r13), %eax
    jne .LbadPath
    jmp .Lphdr
.Lpath_bound:
.else
    mov 5104(%rsp), %rdx
    cmp %rax, %rdx
    je .Lin_first
    /* The relocated literal must fit the same initialized bytes in
     * both coordinates. The moved-symbol rule verifies its data LOAD. */
    cmp $5, %r14d
    jne .LbadPath
    mov -20(%rdi), %ecx
    sub %rcx, %rdx
    jb .LbadPath
    mov -16(%rdi), %ecx
    sub %rcx, %rax
    jb .LbadPath
    cmp %rdx, %rax
    jne .LbadPath
    add $28, %rax
    mov -12(%rdi), %ecx
    cmp %rax, %rcx
    jmp .Lpath_bound
.Lin_first:
    add $28, %eax
    cmp %eax, 32(%r13)              /* Full interpreter in first R span. */
.Lpath_bound:
.endif
    jb .LbadPath
.Lphdr:
    reject .LbadPath
    mov 5088(%rsp), %rsi
    test %rsi, %rsi
    jz .LbadPath
    cmpl $4, 4(%rsi)
    jne .LbadPath
    cmpq $64, 8(%rsi)
    jne .LbadPath
    cmpq $64, 16(%rsi)
    jne .LbadPath
    imul $56, 12(%r13), %eax
    cmp %rax, 32(%rsi)
    jne .LbadPath
    cmp %rax, 40(%rsi)
    jne .LbadPath
    cmpq $8, 48(%rsi)
    jne .LbadPath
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
    cmp $file_bound, %rax             /* Match the immutable input bound. */
    ja .Lbad
    mov %rsp, %rsi
    xor %edi, %edi
    mov $17, %eax
    syscall
    cmp %rdx, %rax
    jne .Lbad

    /* Reserve 64 slots. Only DT_NEEDED can repeat. Slots 38..43 hold
     * GNU tags. The count and direct import offsets have fixed slots. */
    lea 3584(%rsp), %r14
    mov %r14, %rdi
    xor %eax, %eax
    mov $64, %ecx
    rep stosq
    xor %r8d, %r8d
    lea (%rsp,%rdx), %r9
.ifdef ORBITA_ORIGIN
    /* DT_RPATH is mandatory here and must be the sole literal $ORIGIN.
     * No RUNPATH, list, alias, directory suffix or caller-supplied path. */
    movabs $0xfc35fb0bffe, %r10
.else
    /* The standalone profile still rejects every import. A separate
     * linked profile requires an exact set of known dependencies.
     * Neither accepts search paths, TEXTREL, FILTER, AUXILIARY or AUDIT. */
    movabs $0x1c35fb03ffc, %r10
    cmpq $0, 5080(%rsp)
    je .Ltag
    movabs $0xfc35fb03ffe, %r10
.endif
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
    mov %rdx, %rcx
    shr $32, %rcx                   /* All values must fit the narrow plan. */
    jnz .Lbad
    cmp $1, %eax
    jne .Lunique
    test %edx, %edx
    jz .Lbad
    mov count_slot*8(%r14), %ecx
    cmp $catalog_size, %ecx
    jae .Lbad
    mov %rdx, needed_slot*8(%r14,%rcx,8)
    incl count_slot*8(%r14)
    test %ecx, %ecx
    jnz .Ltag
.Lunique:
    bts %rax, %r8
    jc .Lbad
    mov %rdx, (%r14,%rax,8)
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
    jne .LbadTag
    testl $-9, 30*8(%r14)           /* Only DF_BIND_NOW. */
    jnz .LbadTag
    mov 21*8(%r14), %eax
    or 24*8(%r14), %eax             /* DEBUG and BIND_NOW carry no data. */
    jnz .LbadTag

    reject .LbadTag
    /* Fixed-width companion tags. Reject a missing member in either
     * direction, even when an unmatched size field contains zero. */
.macro companion ptr, tag, value
    bt $\ptr, %r8
    jc 1f
    bt $\tag, %r8
    jc .LbadTag
    jmp 2f
1:
    cmpl $\value, \tag*8(%r14)
    jne .LbadTag
2:
.endm
    companion 6, 11, 24             /* SYMTAB, SYMENT */
    companion 7, 9, 24              /* RELA, RELAENT */
    companion 23, 20, 7             /* JMPREL, PLTREL=RELA */
    bt $40, %r8
    jnc .Lcheck_spans
    imul $24, 40*8(%r14), %rax
    test %rax, %rax
    jz .LbadTag
    cmp 8*8(%r14), %rax
    ja .LbadTag                        /* RELACOUNT <= RELASZ / 24. */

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
.ifdef ORBITA_DESKTOP
    cmp $4, %ecx
    jne .Lver_word
    cmpl $5, 16(%r13)               /* SysV hash words in the 5-load order. */
    je .Luint32
.Lver_word:
    cmp $42, %ecx
    jne .Ldouble_word
    cmpl $4, 16(%r13)
    jb .Ldouble_word
.Luint32:
    test $3, %ebx                   /* Elf64_Verneed is word-aligned. */
    jnz .Lbad
    jmp .Lbyte_span
.Ldouble_word:
.else
    cmp $4, %ecx                    /* SysV hash words are Elf64_Word. */
    je .Luint32
    cmp $42, %ecx                   /* Elf64_Verneed has 4-byte alignment. */
    jne .Ldouble_word
.Luint32:
    test $3, %ebx
    jnz .Lbad
    jmp .Lbyte_span
.Ldouble_word:
.endif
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
.ifdef ORBITA_DESKTOP
    /* Only the symbol table can point to the final data load.
     * The SysV nchain check below proves its complete extent. */
    cmp $6, %ecx
    jne .Lspan
    cmpl $5, 16(%r13)
    jne .Lspan
    cmp 104(%r13), %ebx
    jne .Lbad
    jmp .Lnext_rule
.endif
.Lspan:
    cmp %edi, 16(%rsi)
    jne .Lnext_span
    mov (%rsi), %eax
    cmp %rax, %rbx
    jb .Lnext_span
    mov 8(%rsi), %edx
    add %rdx, %rax
    cmp %r9, %rax
.ifdef ORBITA_DESKTOP
    jae .Lnext_rule
.else
    jb .Lnext_span
    lea 20(%rsi), %rax
    cmp %r12, %rax
    jne .Lnext_rule
    movb $1, 5096(%rsp)             /* GOT or array in final LOAD. */
    jmp .Lnext_rule
.endif
.Lnext_span:
    add $20, %rsi
.ifdef ORBITA_DESKTOP
    lea 104(%r13), %rax             /* Never admit other pointers to load #5. */
    cmp %rax, %rsi
    jae .Lbad
.endif
    cmp %r12, %rsi
    jb .Lspan
.ifdef ORBITA_DESKTOP
    jmp .Lbad                       /* Never follow a client pointer. */
.else
    /* A post-link tool may move the dynamic symbols into a dedicated
     * trailing data load. This permits no metadata read from that load.
     * Require its full symbol count from the SysV hash after the bounded
     * version read. Only the linker in the new process uses the symbols. */
    cmpb $6, (%r10)
    jne .Lbad
    cmpl $5, 16(%r13)
    jne .Lbad
    cmpl $5, 60(%r13)               /* Exactly R, RX, RW, RW, RW. */
    jne .Lbad
    cmpl $6, 80(%r13)
    jne .Lbad
    cmpl $6, 100(%r13)
    jne .Lbad
    cmpl $6, -4(%r12)
    jne .Lbad
    mov -12(%r12), %edx
    cmp -8(%r12), %edx
    jne .Lbad
    mov -20(%r12), %eax
    sub %rax, %rbx
    jb .Lbad
    sub %rbx, %rdx
    jb .Lbad
    cmp $24, %rdx
    jb .Lbad
    cmpq $0, 5080(%rsp)
    je .Lbad
    cmpl $2, count_slot*8(%r14)
    jb .Lbad
    mov 5*8(%r14), %rax
    cmp 42*8(%r14), %rax            /* Reverse layout only. */
    jbe .Lbad
    mov %rdx, 61*8(%r14)
    jmp .Lnext_rule
.endif
.Lnext_rule:
    add $4, %r10
    jmp .Lrule
.Lpie_ok:
    mov 5080(%rsp), %r10
    test %r10, %r10
    jz .Lstandalone
.ifndef ORBITA_DESKTOP
    mov 5104(%rsp), %rax
    cmp %r10, %rax
    je .Lpath_ready
    /* A relocated literal must follow a separately checked SYMTAB.
     * Cap the symbol extent at its first byte before matching nchain. */
    sub 6*8(%r14), %rax
    jbe .Lbad
    cmp 61*8(%r14), %rax
    jae .Lbad
    mov %rax, 61*8(%r14)
.Lpath_ready:
.endif
    /* DT_NEEDED, STRTAB, SYMTAB, VERSYM, VERNEED, VERNEEDNUM.
     * Strings and version records remain in the read-only load. */
    movabs $0xe0000000062, %rax
    and %r8, %rax
    movabs $0xe0000000062, %rcx
    cmp %rcx, %rax
    jne .Lbad
    mov 43*8(%r14), %eax
    test %eax, %eax
    jz .Lbad
    cmp count_slot*8(%r14), %eax
    ja .Lbad
.ifndef ORBITA_DESKTOP
    mov 32(%r13), %r15d
.endif
    mov 5*8(%r14), %rax
    add 10*8(%r14), %rax
    cmp %r15, %rax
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
.ifdef ORBITA_DESKTOP
    jmp .Lcatalog
.else
    cmpl $1, count_slot*8(%r14)
    jne .Lcatalog
    mov 1*8(%r14), %rax
    add $10, %rax
    cmp 10*8(%r14), %rax
    ja .Lbad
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
.endif
.Lstandalone:
    mov %r12, %rdi
    jmp .Lsend

.Lcatalog:
    /* In the canonical GNU layout, the tail of dynstr, versym, verneed and
     * its auxiliaries must fit before RELA in the same R span.
     * Read this single interval once, regardless of dependency count. */
    mov 5*8(%r14), %rax
    add 10*8(%r14), %rax
.ifdef ORBITA_DESKTOP
    cmpl $4, 16(%r13)
    jae .Lsplit_order
.endif
    cmp 41*8(%r14), %rax
.ifdef ORBITA_DESKTOP
    ja .Lbad
.else
    jbe .Lgnu_order
    /* LLD puts versions first, then hashes and dynstr. Read the
     * contiguous interval [VERNEED, end of dynstr) exactly once.
     * VERSYM and the hash must remain in the same initial R span. */
    cmp 7*8(%r14), %rax
    ja .Lbad
    mov %rax, %rdx
    mov 42*8(%r14), %r15
    mov 41*8(%r14), %rax
    add $2, %rax
    cmp %r15, %rax
    ja .Lbad
    mov 38*8(%r14), %rax
    cmp %r15, %rax
    jbe .Lbad
    add $16, %rax
    cmp 5*8(%r14), %rax
    ja .Lbad
    mov %r15, %rbx
    sub 5*8(%r14), %rbx             /* Negative dynstr bias, file-bounded. */
    sub %r15, %rdx
    jmp .Lbounded
.Lgnu_order:
.endif
    mov 41*8(%r14), %rax
    add $2, %rax
    cmp 42*8(%r14), %rax
    ja .Lbad
    mov 7*8(%r14), %rdx
    cmp %r15, %rdx
    ja .Lbad
    cmp 42*8(%r14), %rdx
    jbe .Lbad
.Lfind_minimum:
.ifdef ORBITA_ORIGIN
    /* The same immutable suffix must cover the path and every import. */
    mov 15*8(%r14), %rbx
    test %rbx, %rbx
    jz .Lbad
    lea 8(%rbx), %rcx
    cmp 10*8(%r14), %rcx
    ja .Lbad
.else
    mov 10*8(%r14), %rbx
.endif
    xor %ecx, %ecx
.Lminimum:
    mov needed_slot*8(%r14,%rcx,8), %rax
    cmp 10*8(%r14), %rax
    jae .Lbad
    cmp %rbx, %rax
    cmovb %rax, %rbx
    inc %ecx
    cmp count_slot*8(%r14), %ecx
    jb .Lminimum
.ifdef ORBITA_DESKTOP
    cmpl $4, 16(%r13)
    jae .Lsplit_read
.endif
    mov 5*8(%r14), %r15
    add %rbx, %r15
    sub %r15, %rdx
.Lbounded:
    cmp $32, %rdx
    jb .Lbad
    cmp $3584, %rdx
    ja .Lbad
    mov %r15, %r10
    metadata
    lea (%rsp,%rdx), %rbp           /* End of the only readable buffer. */
.ifdef ORBITA_DESKTOP
    jmp .Lstrings
.Lsplit_order:
    /* LLD places the version rows before the GNU hash. Do not read
     * symbol names or the potentially large gap before the first import.
     * SYMTAB, VERSYM, VERNEED, GNU_HASH, STRTAB, RELA are all in R. */
    cmp 7*8(%r14), %rax
    ja .LbadSymbol
.ifndef ORBITA_ORIGIN
    cmpl $5, 16(%r13)
    je .Ltool_order
.endif
    bt $4, %r8                      /* No additional SysV hash in this order. */
    jc .LbadSymbol
    mov 41*8(%r14), %rax
    sub 6*8(%r14), %rax
    jbe .LbadSymbol
    xor %edx, %edx
    mov $24, %ecx
    div %rcx                        /* Count every complete Elf64_Sym. */
    test %rdx, %rdx
    jnz .LbadSymbol
.ifdef ORBITA_ORIGIN
    reject .LbadSymbol
.else
    jmp .Lsymbol_count
.Ltool_order:
    /* Hash header in R. Its two arrays must fit before dynstr. Read
     * the count only, never data from the symbols or the hash arrays. */
    bt $38, %r8
    jnc .LbadSymbol
    testb $3, 41*8(%r14)            /* The 211 halfwords have two padding bytes. */
    jnz .LbadSymbol
    reject .LbadSymbol
    mov 4*8(%r14), %r10
    mov 38*8(%r14), %rax
    add $16, %rax
    cmp %rax, %r10
    jb .LbadSymbol
    lea 8(%r10), %rdx
    cmp 5*8(%r14), %rdx
    ja .LbadSymbol
    mov $8, %edx
    metadata
    mov (%rsp), %edx
    test %edx, %edx
    jz .LbadSymbol
    mov 4(%rsp), %eax
    test %eax, %eax
    jz .LbadSymbol
    add %rax, %rdx
    lea 8(%r10,%rdx,4), %rdx
    cmp 5*8(%r14), %rdx
    ja .LbadSymbol
    imul $24, %rax, %rdx
    add $64, %rdx
    mov 112(%r13), %ecx
    cmp %rcx, %rdx                  /* Complete symbols up to PT_INTERP. */
    jne .LbadSymbol
.Lsymbol_count:
.endif
    mov 41*8(%r14), %rdx
    lea (%rdx,%rax,2), %rax
    mov 42*8(%r14), %r15
    mov %r15, %rdx
    sub %rax, %rdx
    cmp $2, %rdx                    /* VERSYM plus optional word padding. */
    ja .LbadSymbol
    mov 38*8(%r14), %rdx
    lea 16(%rdx), %rax
    cmp 5*8(%r14), %rax
    ja .LbadSymbol
    sub %r15, %rdx                  /* [VERNEED, GNU_HASH). */
    cmp $32, %rdx
    jb .LbadSymbol
    cmp $3584, %rdx
    ja .LbadSymbol
    jmp .Lfind_minimum
.Lsplit_read:
    mov 10*8(%r14), %r9
    sub %rbx, %r9                   /* [first needed, end of dynstr). */
    lea (%rdx,%r9), %rax
    cmp $3584, %rax                 /* Same combined scratch and read bound. */
    ja .Lbad
    mov %r15, %r10
    metadata
    lea (%rsp,%rdx), %rbp           /* End of rows, start of string suffix. */
    mov 5*8(%r14), %r10
    add %rbx, %r10
    sub %rdx, %rbx                  /* String bias relative to rsp. */
    mov %r9, %rdx
    mov %rbp, %rsi
    xor %edi, %edi
    mov $17, %eax
    syscall
    cmp %rdx, %rax
    jne .Lbad
.Lstrings:
.else
    test %rbx, %rbx
    jns .Lstrings
    mov 38*8(%r14), %rax
    sub %r15, %rax
    lea (%rsp,%rax), %rbp           /* First hash bounds the version lists. */
    cmpq $0, 61*8(%r14)
    je .Lstrings
    cmpb $0, 5096(%rsp)             /* Dedicated to data, no other tables. */
    jne .Lbad
    /* The moved table must contain all nchain complete Elf64_Sym
     * records. The hash header and both arrays must precede dynstr.
     * The read above and all dereferences below stay in the R span. */
    mov 4*8(%r14), %rcx
    mov 38*8(%r14), %rax
    add $16, %rax
    cmp %rax, %rcx
    jb .Lbad
    lea 8(%rcx), %rdx
    cmp 5*8(%r14), %rdx
    ja .Lbad
    sub %r15, %rcx
    mov (%rsp,%rcx), %eax
    test %eax, %eax
    jz .Lbad
    mov 4(%rsp,%rcx), %ecx
    test %ecx, %ecx
    jz .Lbad
    add %rcx, %rax
    lea (%rdx,%rax,4), %rdx
    cmp 5*8(%r14), %rdx
    ja .Lbad
    mov 41*8(%r14), %rax
    lea (%rax,%rcx,2), %rax
    cmp %r15, %rax
    ja .Lbad
    imul $24, %rcx, %rcx
    cmp 61*8(%r14), %rcx
    ja .Lbad
.Lstrings:
.endif
    mov 10*8(%r14), %rax
    sub %rbx, %rax
    cmpb $0, -1(%rsp,%rax)
    jne .Lbad

.ifdef ORBITA_ORIGIN
    /* The slot is positive and all eight bytes lie in the suffix. */
    mov 15*8(%r14), %rax
    sub %rbx, %rax
    movabs $0x004e494749524f24, %rdx
    cmp %rdx, (%rsp,%rax)
    jne .Lbad
.endif
    /* Match exact NUL-terminated SONAMEs in the reader, never hand a
     * path to the kernel. Reject a repeated name even at another offset. */
    xor %r8d, %r8d
    xor %r9d, %r9d
.Limport:
    mov needed_slot*8(%r14,%r9,8), %rax
    mov 10*8(%r14), %rdx
    sub %rax, %rdx
.ifndef ORBITA_DESKTOP
    jbe .Lbad                       /* LLD order bypasses .Lminimum. */
.endif
    sub %rbx, %rax
    add %rsp, %rax
    xor %r10d, %r10d
.ifdef ORBITA_DESKTOP
    lea .Ldesktop_names(%rip), %r11
.else
    lea .Lnames(%rip), %r11
.endif
.Lcandidate:
    movzbl (%r11), %ecx
    test %ecx, %ecx
    jz .Lbad
    lea 1(%r11), %rdi
    lea (%rdi,%rcx), %r11
    cmp %rcx, %rdx
    jb .Ldifferent
    mov %rax, %rsi
    repe cmpsb
    je .Lmatched
.Ldifferent:
    inc %r10d
    jmp .Lcandidate
.Lmatched:
.ifdef ORBITA_DESKTOP
    bts %r10, %r8
.else
    bts %r10d, %r8d
.endif
    jc .Lbad
    inc %r9d
    cmp count_slot*8(%r14), %r9d
    jb .Limport
    test $1, %r8d                   /* libc remains mandatory. */
    jz .Lbad

    /* Each group belongs to a distinct direct import. Every byte of
     * its header and contiguous auxiliary rows must be in this buffer. */
    mov 42*8(%r14), %rsi
    sub %r15, %rsi
    add %rsp, %rsi
    mov 43*8(%r14), %r9d
    xor %r10d, %r10d                /* Zero for adjacent lists. */
.Lgroup:
    lea 16(%rsi), %rdi
    cmp %rbp, %rdi
    ja .Lbad
    cmpw $1, (%rsi)
    jne .Lbad
    /* In the split order, LLD may pack all group headers first.
     * Derive every cursor from validated counts, never from offsets
     * supplied by the client. Only the first header selects the order. */
    cmp 43*8(%r14), %r9d
    jne .Lcursor
    cmpl $16, 8(%rsi)
    je .Lcursor
.ifdef ORBITA_DESKTOP
    cmpl $4, 16(%r13)
    jb .Lbad
.else
    test %rbx, %rbx
    jns .Lbad
.endif
    imul $16, %r9d, %r10d
    add %rsi, %r10                  /* First packed auxiliary row. */
.Lcursor:
    test %r10, %r10
    cmovnz %r10, %rdi
    mov %rdi, %rax
    sub %rsi, %rax
    cmp 8(%rsi), %eax
    jne .Lbad
    mov 4(%rsi), %eax
    xor %ecx, %ecx
.Lowner_name:
    cmp needed_slot*8(%r14,%rcx,8), %rax
    je .Lconsume_name
    inc %ecx
    cmp count_slot*8(%r14), %ecx
    jb .Lowner_name
    jmp .Lbad
    /* Keep the shared refusal target near the densest short branches. */
.Lbad:
    mov $126, %edi
.Lexit:
    mov $60, %eax
    syscall
    ud2
.Lconsume_name:
    movq $-1, needed_slot*8(%r14,%rcx,8)
    movzwl 2(%rsi), %edx
    lea -1(%rdx), %eax
    cmp $63, %eax
    ja .Lbad
    shl $4, %edx
    add %rdx, %rdi
    cmp %rbp, %rdi
    ja .Lbad
    lea 16(%rdx), %eax
    test %r10, %r10
    jz .Lstep
    mov %rdi, %r10                  /* Auxiliaries of the following group. */
    mov $16, %eax
.Lstep:
    lea (%rsi,%rax), %r11           /* Following header if one remains. */
    dec %r9d
    jnz .Ldistance
    xor %eax, %eax
.Ldistance:
    cmp 12(%rsi), %eax
    jne .Lbad
    mov %rdi, %rsi
    sub %rdx, %rsi                  /* Validated start of this list. */
.Lauxiliary:
    mov 8(%rsi), %eax
    test %eax, %eax
    jz .Lbad
    cmp 10*8(%r14), %eax
    jae .Lbad
    sub $16, %edx
    jz .Lfinal_aux
    cmpl $16, 12(%rsi)
    jne .Lbad
    add $16, %rsi
    jmp .Lauxiliary
.Lfinal_aux:
    cmpl $0, 12(%rsi)
    jne .Lbad
    mov %rdi, %rsi
    test %r9d, %r9d
    cmovnz %r11, %rsi
    jnz .Lgroup
    cmp %rbp, %rsi
    je .Lversions_done
.ifdef ORBITA_DESKTOP
    cmpl $4, 16(%r13)
    jb .Lbad
.else
    test %rbx, %rbx
    jns .Lbad
.endif
    mov %rbp, %rax
    sub %rsi, %rax
    cmp $7, %rax
    ja .Lbad
.Lalignment:
    cmpb $0, (%rsi)
    jne .Lbad
    inc %rsi
    cmp %rbp, %rsi
    jne .Lalignment
.Lversions_done:
.ifdef ORBITA_ORIGIN
    /* Closed set of 34 direct dependencies, including the system linker.
     * A profile 7 result cannot be consumed as an ordinary profile 5. */
    movabs $0x7fffffc76f, %rax
    cmp %rax, %r8
    jne .Lbad
    movl $7, 20(%r13)
    mov %r8, (%r12)
    add $8, %r12
    jmp .Lstandalone
.else
.ifdef ORBITA_DESKTOP
    mov 16(%r13), %eax
    cmp $4, %eax
    jb .Lshort_mask
    je .Lwide_mask
    cmp $0x2000000f, %r8            /* Exactly five existing direct IDs. */
    jne .Lbad
.Lwide_mask:
    inc %eax
    mov %eax, 20(%r13)              /* Profile 5 or 6 and trailing u64 mask. */
    mov %r8, (%r12)
    add $8, %r12
    jmp .Lstandalone
.Lshort_mask:
    cmp $0x7fff, %r8                /* The three-LOAD catalog is unchanged. */
    ja .Lbad
.endif
    shl $8, %r8d
.ifdef ORBITA_DESKTOP
    or $4, %r8d                     /* Distinct desktop catalog, profile 4. */
.else
    or $3, %r8d                     /* 16-bit direct mask, profile 3. */
.endif
    mov %r8d, 20(%r13)
    jmp .Lstandalone
.endif

.ifdef ORBITA_DESKTOP
.Ldesktop_names:
    /* Bits 0..14 in source::DesktopImage::imports(). */
    .byte 10
    .asciz "libc.so.6"
    .byte 11
    .asciz "libdl.so.2"
    .byte 10
    .asciz "libm.so.6"
    .byte 16
    .asciz "libpthread.so.0"
    .byte 23
    .asciz "libpangocairo-1.0.so.0"
    .byte 14
    .asciz "libcairo.so.2"
    .byte 16
    .asciz "libgio-2.0.so.0"
    .byte 21
    .asciz "libpangoft2-1.0.so.0"
    .byte 18
    .asciz "libpango-1.0.so.0"
    .byte 20
    .asciz "libgobject-2.0.so.0"
    .byte 17
    .asciz "libglib-2.0.so.0"
    .byte 17
    .asciz "libfreetype.so.6"
    .byte 19
    .asciz "libfontconfig.so.1"
    .byte 11
    .asciz "librt.so.1"
    .byte 21
    .asciz "ld-linux-x86-64.so.2"
    /* Profile 5 can use bits 15..36. Profile 6 allows only bit 29 here. */
    .byte 12
    .asciz "libX11.so.6"
    .byte 19
    .asciz "libXcomposite.so.1"
    .byte 16
    .asciz "libXdamage.so.1"
    .byte 13
    .asciz "libXext.so.6"
    .byte 15
    .asciz "libXfixes.so.3"
    .byte 15
    .asciz "libXrandr.so.2"
    .byte 15
    .asciz "libasound.so.2"
    .byte 16
    .asciz "libatk-1.0.so.0"
    .byte 23
    .asciz "libatk-bridge-2.0.so.0"
    .byte 14
    .asciz "libatspi.so.0"
    .byte 13
    .asciz "libcups.so.2"
    .byte 15
    .asciz "libdbus-1.so.3"
    .byte 14
    .asciz "libexpat.so.1"
    .byte 12
    .asciz "libgbm.so.1"
    .byte 14
    .asciz "libgcc_s.so.1"
    .byte 12
    .asciz "libnspr4.so"
    .byte 11
    .asciz "libnss3.so"
    .byte 15
    .asciz "libnssutil3.so"
    .byte 13
    .asciz "libsmime3.so"
    .byte 13
    .asciz "libudev.so.1"
    .byte 12
    .asciz "libxcb.so.1"
    .byte 18
    .asciz "libxkbcommon.so.0"
.ifdef ORBITA_ORIGIN
    .byte 14
    .asciz "libgtk-3.so.0"
    .byte 13
    .asciz "libffmpeg.so"
.endif
    .byte 0
.else
.Lnames:
    /* Stable bit positions. Keep in sync with store/linked/catalog.rs. */
    .byte 10
    .asciz "libc.so.6"
    .byte 12
    .asciz "libcap.so.2"
    .byte 13
    .asciz "libgmp.so.10"
    .byte 11
    .asciz "libjq.so.1"
    .byte 10
    .asciz "libm.so.6"
    .byte 13
    .asciz "libmpfr.so.6"
    .byte 13
    .asciz "libonig.so.5"
    .byte 16
    .asciz "libpcre2-8.so.0"
    .byte 17
    .asciz "libreadline.so.8"
    .byte 16
    .asciz "libselinux.so.1"
    .byte 16
    .asciz "libsigsegv.so.2"
    .byte 14
    .asciz "libtinfo.so.6"
    .byte 12
    .asciz "libffi.so.8"
    .byte 23
    .asciz "libwayland-client.so.0"
    .byte 14
    .asciz "libgcc_s.so.1"
    .byte 16
    .asciz "libpthread.so.0"
    .byte 0
.endif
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
.size _start,.-_start
.section .note.GNU-stack,"",@progbits
