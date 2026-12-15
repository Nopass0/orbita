/* Internal process-control operations shared with orbita_abi::nr. */
#ifndef ORBITA_C_JOB_H
#define ORBITA_C_JOB_H
#include <stdint.h>
enum {
    JOB_PPID = 144, JOB_PGID, JOB_SID, JOB_SETPGID, JOB_SETSID,
    JOB_KILL, JOB_PENDING, JOB_POLICY, JOB_MASK, JOB_SIGNAL_EXIT
};
int64_t orb_process_control(unsigned op, int32_t a, uint32_t b, uint32_t c, uint32_t flags);
int64_t orb_process_signal_entry(uintptr_t entry, uintptr_t stack_top);
int64_t orb_process_signal_return(void);
int64_t orb_process_alarm(uint64_t deadline_ms);
void orb_signal_start(void);
void orb_signal_after_fork(void);
void orb_signal_poll(void);
void orb_signal_reset_interrupt(void);
int orb_signal_take_interrupt(void);
#endif
