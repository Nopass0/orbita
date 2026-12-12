#ifndef ORBITA_FREESTANDING_STDATOMIC_H
#define ORBITA_FREESTANDING_STDATOMIC_H

/* C11 atomics on the compiler's __atomic builtins. On x86-64 the integer and
 * pointer widths below lower to plain loads/stores or lock-prefixed
 * instructions; no libatomic is linked. */
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef enum {
    memory_order_relaxed = 0,
    memory_order_consume = 1,
    memory_order_acquire = 2,
    memory_order_release = 3,
    memory_order_acq_rel = 4,
    memory_order_seq_cst = 5
} memory_order;

#ifdef __cplusplus
/* The SDK's C++17 compatibility layer uses __atomic operations on
 * naturally aligned scalar storage. Do not access that storage directly. */
#define ORB_ATOMIC_BOOL bool
#define ORB_ATOMIC_TYPE(type) type
#else
#define ORB_ATOMIC_BOOL _Bool
#define ORB_ATOMIC_TYPE(type) _Atomic(type)
#endif
typedef ORB_ATOMIC_TYPE(ORB_ATOMIC_BOOL) atomic_bool;
typedef ORB_ATOMIC_TYPE(char) atomic_char;
typedef ORB_ATOMIC_TYPE(signed char) atomic_schar;
typedef ORB_ATOMIC_TYPE(unsigned char) atomic_uchar;
typedef ORB_ATOMIC_TYPE(short) atomic_short;
typedef ORB_ATOMIC_TYPE(unsigned short) atomic_ushort;
typedef ORB_ATOMIC_TYPE(int) atomic_int;
typedef ORB_ATOMIC_TYPE(unsigned int) atomic_uint;
typedef ORB_ATOMIC_TYPE(long) atomic_long;
typedef ORB_ATOMIC_TYPE(unsigned long) atomic_ulong;
typedef ORB_ATOMIC_TYPE(long long) atomic_llong;
typedef ORB_ATOMIC_TYPE(unsigned long long) atomic_ullong;
typedef ORB_ATOMIC_TYPE(wchar_t) atomic_wchar_t;
typedef ORB_ATOMIC_TYPE(int_least8_t) atomic_int_least8_t;
typedef ORB_ATOMIC_TYPE(uint_least8_t) atomic_uint_least8_t;
typedef ORB_ATOMIC_TYPE(int_least16_t) atomic_int_least16_t;
typedef ORB_ATOMIC_TYPE(uint_least16_t) atomic_uint_least16_t;
typedef ORB_ATOMIC_TYPE(int_least32_t) atomic_int_least32_t;
typedef ORB_ATOMIC_TYPE(uint_least32_t) atomic_uint_least32_t;
typedef ORB_ATOMIC_TYPE(int_least64_t) atomic_int_least64_t;
typedef ORB_ATOMIC_TYPE(uint_least64_t) atomic_uint_least64_t;
typedef ORB_ATOMIC_TYPE(int_fast8_t) atomic_int_fast8_t;
typedef ORB_ATOMIC_TYPE(uint_fast8_t) atomic_uint_fast8_t;
typedef ORB_ATOMIC_TYPE(int_fast16_t) atomic_int_fast16_t;
typedef ORB_ATOMIC_TYPE(uint_fast16_t) atomic_uint_fast16_t;
typedef ORB_ATOMIC_TYPE(int_fast32_t) atomic_int_fast32_t;
typedef ORB_ATOMIC_TYPE(uint_fast32_t) atomic_uint_fast32_t;
typedef ORB_ATOMIC_TYPE(int_fast64_t) atomic_int_fast64_t;
typedef ORB_ATOMIC_TYPE(uint_fast64_t) atomic_uint_fast64_t;
typedef ORB_ATOMIC_TYPE(intptr_t) atomic_intptr_t;
typedef ORB_ATOMIC_TYPE(uintptr_t) atomic_uintptr_t;
typedef ORB_ATOMIC_TYPE(size_t) atomic_size_t;
typedef ORB_ATOMIC_TYPE(ptrdiff_t) atomic_ptrdiff_t;
typedef ORB_ATOMIC_TYPE(intmax_t) atomic_intmax_t;
typedef ORB_ATOMIC_TYPE(uintmax_t) atomic_uintmax_t;

#define ATOMIC_BOOL_LOCK_FREE 2
#define ATOMIC_CHAR_LOCK_FREE 2
#define ATOMIC_CHAR16_T_LOCK_FREE 2
#define ATOMIC_CHAR32_T_LOCK_FREE 2
#define ATOMIC_WCHAR_T_LOCK_FREE 2
#define ATOMIC_SHORT_LOCK_FREE 2
#define ATOMIC_INT_LOCK_FREE 2
#define ATOMIC_LONG_LOCK_FREE 2
#define ATOMIC_LLONG_LOCK_FREE 2
#define ATOMIC_POINTER_LOCK_FREE 2

#define ATOMIC_VAR_INIT(value) (value)
#define kill_dependency(value) (value)

/* Clang C uses the C11 builtins on _Atomic storage. GCC C accepts
 * qualified pointers in __atomic; both compilers use __atomic in C++. */
#if defined(__clang__) && !defined(__cplusplus)
#define ORB_ATOMIC_LOAD(object, order) __c11_atomic_load((object), (order))
#define ORB_ATOMIC_STORE(object, desired, order) __c11_atomic_store((object), (desired), (order))
#define ORB_ATOMIC_EXCHANGE(object, desired, order) __c11_atomic_exchange((object), (desired), (order))
#define ORB_ATOMIC_COMPARE_STRONG(object, expected, desired, success, failure) \
    __c11_atomic_compare_exchange_strong((object), (expected), (desired), (success), (failure))
#define ORB_ATOMIC_COMPARE_WEAK(object, expected, desired, success, failure) \
    __c11_atomic_compare_exchange_weak((object), (expected), (desired), (success), (failure))
#define ORB_ATOMIC_FETCH(object, operand, order, operation) \
    __c11_atomic_fetch_##operation((object), (operand), (order))
#define ORB_ATOMIC_THREAD_FENCE(order) __c11_atomic_thread_fence(order)
#define ORB_ATOMIC_SIGNAL_FENCE(order) __c11_atomic_signal_fence(order)
#define ORB_ATOMIC_IS_LOCK_FREE(object) __c11_atomic_is_lock_free(sizeof(*(object)))
#else
#define ORB_ATOMIC_LOAD(object, order) __atomic_load_n((object), (order))
#define ORB_ATOMIC_STORE(object, desired, order) __atomic_store_n((object), (desired), (order))
#define ORB_ATOMIC_EXCHANGE(object, desired, order) __atomic_exchange_n((object), (desired), (order))
#define ORB_ATOMIC_COMPARE_STRONG(object, expected, desired, success, failure) \
    __atomic_compare_exchange_n((object), (expected), (desired), 0, (success), (failure))
#define ORB_ATOMIC_COMPARE_WEAK(object, expected, desired, success, failure) \
    __atomic_compare_exchange_n((object), (expected), (desired), 1, (success), (failure))
#define ORB_ATOMIC_FETCH(object, operand, order, operation) \
    __atomic_fetch_##operation((object), (operand), (order))
#define ORB_ATOMIC_THREAD_FENCE(order) __atomic_thread_fence(order)
#define ORB_ATOMIC_SIGNAL_FENCE(order) __atomic_signal_fence(order)
#define ORB_ATOMIC_IS_LOCK_FREE(object) __atomic_is_lock_free(sizeof(*(object)), (object))
#endif

#define atomic_init(object, desired) ORB_ATOMIC_STORE((object), (desired), memory_order_relaxed)

#define atomic_thread_fence(order) ORB_ATOMIC_THREAD_FENCE(order)
#define atomic_signal_fence(order) ORB_ATOMIC_SIGNAL_FENCE(order)
#define atomic_is_lock_free(object) ORB_ATOMIC_IS_LOCK_FREE(object)

#define atomic_store(object, desired) atomic_store_explicit((object), (desired), memory_order_seq_cst)
#define atomic_store_explicit(object, desired, order) ORB_ATOMIC_STORE((object), (desired), (order))
#define atomic_load(object) atomic_load_explicit((object), memory_order_seq_cst)
#define atomic_load_explicit(object, order) ORB_ATOMIC_LOAD((object), (order))
#define atomic_exchange(object, desired) atomic_exchange_explicit((object), (desired), memory_order_seq_cst)
#define atomic_exchange_explicit(object, desired, order) \
    ORB_ATOMIC_EXCHANGE((object), (desired), (order))
#define atomic_compare_exchange_strong(object, expected, desired) \
    atomic_compare_exchange_strong_explicit((object), (expected), (desired), \
        memory_order_seq_cst, memory_order_seq_cst)
#define atomic_compare_exchange_strong_explicit(object, expected, desired, success, failure) \
    ORB_ATOMIC_COMPARE_STRONG((object), (expected), (desired), (success), (failure))
#define atomic_compare_exchange_weak(object, expected, desired) \
    atomic_compare_exchange_weak_explicit((object), (expected), (desired), \
        memory_order_seq_cst, memory_order_seq_cst)
#define atomic_compare_exchange_weak_explicit(object, expected, desired, success, failure) \
    ORB_ATOMIC_COMPARE_WEAK((object), (expected), (desired), (success), (failure))

#define atomic_fetch_add(object, operand) atomic_fetch_add_explicit((object), (operand), memory_order_seq_cst)
#define atomic_fetch_add_explicit(object, operand, order) ORB_ATOMIC_FETCH((object), (operand), (order), add)
#define atomic_fetch_sub(object, operand) atomic_fetch_sub_explicit((object), (operand), memory_order_seq_cst)
#define atomic_fetch_sub_explicit(object, operand, order) ORB_ATOMIC_FETCH((object), (operand), (order), sub)
#define atomic_fetch_or(object, operand) atomic_fetch_or_explicit((object), (operand), memory_order_seq_cst)
#define atomic_fetch_or_explicit(object, operand, order) ORB_ATOMIC_FETCH((object), (operand), (order), or)
#define atomic_fetch_xor(object, operand) atomic_fetch_xor_explicit((object), (operand), memory_order_seq_cst)
#define atomic_fetch_xor_explicit(object, operand, order) ORB_ATOMIC_FETCH((object), (operand), (order), xor)
#define atomic_fetch_and(object, operand) atomic_fetch_and_explicit((object), (operand), memory_order_seq_cst)
#define atomic_fetch_and_explicit(object, operand, order) ORB_ATOMIC_FETCH((object), (operand), (order), and)

/* A one-bit flag with its own operations (no atomics on the struct itself). */
typedef struct { ORB_ATOMIC_TYPE(ORB_ATOMIC_BOOL) value; } atomic_flag;
#ifdef __cplusplus
#define ATOMIC_FLAG_INIT { false }
#else
#define ATOMIC_FLAG_INIT { 0 }
#endif
#define atomic_flag_test_and_set(object) \
    ORB_ATOMIC_EXCHANGE(&(object)->value, 1, memory_order_seq_cst)
#define atomic_flag_test_and_set_explicit(object, order) \
    ORB_ATOMIC_EXCHANGE(&(object)->value, 1, (order))
#define atomic_flag_clear(object) ORB_ATOMIC_STORE(&(object)->value, 0, memory_order_seq_cst)
#define atomic_flag_clear_explicit(object, order) \
    ORB_ATOMIC_STORE(&(object)->value, 0, (order))

#ifdef __cplusplus
}
#endif

#endif
