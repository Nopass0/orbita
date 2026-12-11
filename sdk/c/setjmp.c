#include "setjmp.h"

#include <stddef.h>

/* x86-64 SysV context switch. Both entry points are module assembly so that
 * the saved stack pointer and resume address belong to setjmp's caller, not
 * to a C prologue. The caller pointer arrives in %rdi and jmp_buf is one
 * struct orb_jmp_frame (passed as a pointer to its first field).
 *
 * The offsets below are checked against the public header at compile time.
 * longjmp restores the callee-saved registers, switches to the caller's stack
 * and jumps to the saved resume address; it therefore returns from the
 * original setjmp call, not from longjmp itself. */

#define ORB_ASM_TEXT_(token) #token
#define ORB_ASM_TEXT(token) ORB_ASM_TEXT_(token)

/* ELF linkers otherwise assume this asm unit needs an executable stack.
 * The COFF objects used by the Windows host toolchain have no such note. */
#if defined(__ELF__)
#define ORB_ASM_END ".section .note.GNU-stack,\"\",@progbits\n"
#else
#define ORB_ASM_END
#endif

_Static_assert(offsetof(struct orb_jmp_frame, rbx) == 0, "jmp_buf rbx offset");
_Static_assert(offsetof(struct orb_jmp_frame, rbp) == 8, "jmp_buf rbp offset");
_Static_assert(offsetof(struct orb_jmp_frame, r12) == 16, "jmp_buf r12 offset");
_Static_assert(offsetof(struct orb_jmp_frame, r13) == 24, "jmp_buf r13 offset");
_Static_assert(offsetof(struct orb_jmp_frame, r14) == 32, "jmp_buf r14 offset");
_Static_assert(offsetof(struct orb_jmp_frame, r15) == 40, "jmp_buf r15 offset");
_Static_assert(offsetof(struct orb_jmp_frame, rsp) == 48, "jmp_buf rsp offset");
_Static_assert(offsetof(struct orb_jmp_frame, rip) == 56, "jmp_buf rip offset");

__asm__(
    ".text\n"
    ".p2align 4\n"
    ".globl " ORB_ASM_TEXT(setjmp) "\n"
    ORB_ASM_TEXT(setjmp) ":\n"
    "    movq %rbx, 0(%rdi)\n"
    "    movq %rbp, 8(%rdi)\n"
    "    movq %r12, 16(%rdi)\n"
    "    movq %r13, 24(%rdi)\n"
    "    movq %r14, 32(%rdi)\n"
    "    movq %r15, 40(%rdi)\n"
    /* On entry %rsp points at the return address; after ret it is 8 higher. */
    "    leaq 8(%rsp), %rdx\n"
    "    movq %rdx, 48(%rdi)\n"
    "    movq (%rsp), %rdx\n"
    "    movq %rdx, 56(%rdi)\n"
    "    xorl %eax, %eax\n"
    "    ret\n"
    ".p2align 4\n"
    ".globl " ORB_ASM_TEXT(longjmp) "\n"
    ORB_ASM_TEXT(longjmp) ":\n"
    /* A zero value must make setjmp return 1, never 0. */
    "    movl %esi, %eax\n"
    "    testl %eax, %eax\n"
    "    jne .Lorb_longjmp_value\n"
    "    movl $1, %eax\n"
    ".Lorb_longjmp_value:\n"
    "    movq 0(%rdi), %rbx\n"
    "    movq 8(%rdi), %rbp\n"
    "    movq 16(%rdi), %r12\n"
    "    movq 24(%rdi), %r13\n"
    "    movq 32(%rdi), %r14\n"
    "    movq 40(%rdi), %r15\n"
    "    movq 56(%rdi), %rdx\n"
    "    movq 48(%rdi), %rsp\n"
    "    jmp *%rdx\n"
    ORB_ASM_END);
