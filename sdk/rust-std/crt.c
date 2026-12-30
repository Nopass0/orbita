/* The compiler's normal C main enters Rust's lang_start and Termination.
 * Orbita dispatches orb_main from the ORBIMG header. runtime.c owns that entry. */
#include <stdint.h>
#include "../c/thread_fp.h"

extern void thrd_yield(void);
extern int orb_std_set_quantum(uintptr_t, uintptr_t, uintptr_t);
extern char __orb_preempt_start[], __orb_preempt_end[];
extern void orb_thread_quantum(void);

/* Interrupted Rust code uses no red zone. Save the complete asynchronously
 * live register set and align the scratch frame before entering SysV C.
 * The kernel retains the resume PC until this thunk has saved the registers. */
__asm__(
    ".text\n"
    ".globl orb_thread_quantum\n"
    "orb_thread_quantum:\n"
    "  pushq $0\n"       /* return PC */
    "  pushfq\n"
    "  pushq %rax\n  pushq %rcx\n  pushq %rdx\n"
    "  pushq %rdi\n  pushq %rsi\n  pushq %r8\n  pushq %r9\n"
    "  pushq %r10\n  pushq %r11\n  pushq %rbp\n"
    "  movq %rsp, %rbp\n  andq $-16, %rsp\n  subq $768, %rsp\n"
    ORB_SAVE_FP("%rsp")
    "  cld\n"
    "  call orb_std_interrupted_pc\n  movq %rax, 88(%rbp)\n"
    "  call thrd_yield\n"
    ORB_RESTORE_FP("%rsp")
    "  movq %rbp, %rsp\n"
    "  popq %rbp\n  popq %r11\n  popq %r10\n  popq %r9\n"
    "  popq %r8\n  popq %rsi\n  popq %rdi\n  popq %rdx\n"
    "  popq %rcx\n  popq %rax\n  popfq\n  ret\n"
);

extern int orb_process_argv(char ***argv);
extern int main(int argc, char **argv);
int orb_app_main(void) {
    orb_thread_init();
    orb_std_set_quantum((uintptr_t)__orb_preempt_start, (uintptr_t)__orb_preempt_end,
                        (uintptr_t)orb_thread_quantum);
    char **argv;
    int argc = orb_process_argv(&argv);
    return main(argc, argv);
}
