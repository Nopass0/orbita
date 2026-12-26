/* Exercise the C11 atomics header on the host compiler builtins. */
#include <assert.h>
#include <stdatomic.h>
#include <stdio.h>

int main(void) {
    atomic_int value = ATOMIC_VAR_INIT(5);
    assert(atomic_load(&value) == 5);
    atomic_store(&value, 7);
    assert(atomic_load_explicit(&value, memory_order_relaxed) == 7);
    assert(atomic_exchange(&value, 9) == 7);
    assert(atomic_fetch_add(&value, 3) == 9 && atomic_load(&value) == 12);
    assert(atomic_fetch_sub(&value, 2) == 12 && atomic_load(&value) == 10);
    assert(atomic_fetch_or(&value, 5) == 10 && atomic_load(&value) == 15);
    assert(atomic_fetch_and(&value, 6) == 15 && atomic_load(&value) == 6);
    assert(atomic_fetch_xor(&value, 3) == 6 && atomic_load(&value) == 5);
    int expected = 5;
    assert(atomic_compare_exchange_strong(&value, &expected, 8));
    assert(atomic_load(&value) == 8 && expected == 5);
    expected = 1;
    assert(!atomic_compare_exchange_strong(&value, &expected, 2));
    assert(atomic_load(&value) == 8 && expected == 8);
    atomic_flag flag = ATOMIC_FLAG_INIT;
    assert(!atomic_flag_test_and_set(&flag));
    assert(atomic_flag_test_and_set(&flag));
    atomic_flag_clear(&flag);
    assert(!atomic_flag_test_and_set(&flag));
    atomic_thread_fence(memory_order_seq_cst);
    atomic_signal_fence(memory_order_acquire);
    assert(atomic_is_lock_free(&value));
    atomic_uintptr_t pointer = ATOMIC_VAR_INIT((uintptr_t)0);
    assert(atomic_fetch_add(&pointer, 16) == 0 && atomic_load(&pointer) == 16);
    printf("C atomics: load/store/exchange/CAS/fetch/flags/fences checked\n");
    return 0;
}
