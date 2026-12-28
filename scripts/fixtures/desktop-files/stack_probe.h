/* Guest only. With these two short command lines the initial RSP belongs
 * to the highest of 64 groups. Touch disjoint groups without moving RSP. */
typedef unsigned long long Word;
#define GROUP 32768ULL
#define STAMP 0x123456789abcdef0ULL

static Word stack_group(void) {
    Word sp;
    __asm__ volatile ("movq %%rsp,%0" : "=r"(sp));
    return sp & ~(GROUP - 1);
}

static int probe(Word group) {
    Word zero, saved;
    unsigned char carry;
    /* Both accesses must resume at the interrupted instruction. Check flags,
     * a caller-saved vector register and a GPR across the two faults. */
    __asm__ volatile (
        "movq %[stamp],%%xmm5\n\t"
        "movq %[stamp],%%r11\n\t"
        "stc\n\t"
        "movq (%[first]),%[zero]\n\t"
        "movq %%xmm5,(%[second])\n\t"
        "setc %[carry]\n\t"
        "movq %%r11,%[saved]"
        : [zero] "=&r"(zero), [carry] "=q"(carry), [saved] "=r"(saved)
        : [first] "r"(group - 2*GROUP), [second] "r"(group - 4*GROUP), [stamp] "r"(STAMP)
        : "r11", "xmm5", "cc", "memory");
    return !zero && carry && saved == STAMP && *(volatile Word *)(group - 4*GROUP) == STAMP;
}
