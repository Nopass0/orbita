#ifndef ORBITA_ATOMIC_PROBE_H
#define ORBITA_ATOMIC_PROBE_H
#include <stdatomic.h>

/* Exercise the C11 atomics header in the guest. */
static int atomic_probe(void) {
    atomic_int value = ATOMIC_VAR_INIT(5);
    if (atomic_load(&value) != 5) return 0;
    atomic_store(&value, 7);
    if (atomic_exchange(&value, 9) != 7) return 0;
    if (atomic_fetch_add(&value, 3) != 9 || atomic_load(&value) != 12) return 0;
    int expected = 12;
    if (!atomic_compare_exchange_strong(&value, &expected, 20)) return 0;
    expected = 0;
    if (atomic_compare_exchange_strong(&value, &expected, 1)) return 0;
    if (expected != 20 || atomic_load(&value) != 20) return 0;
    atomic_flag flag = ATOMIC_FLAG_INIT;
    if (atomic_flag_test_and_set(&flag)) return 0;
    if (!atomic_flag_test_and_set(&flag)) return 0;
    atomic_flag_clear(&flag);
    atomic_thread_fence(memory_order_seq_cst);
    if (!atomic_is_lock_free(&value)) return 0;
    return 1;
}
#endif
