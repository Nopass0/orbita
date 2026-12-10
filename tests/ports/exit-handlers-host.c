#include <assert.h>
#include <setjmp.h>
#include <stdlib.h>

int test_atexit(void (*callback)(void));
_Noreturn void test__Exit(int status);
_Noreturn void test_exit(int status);
void orb_c_drain_exit_handlers(void);

static jmp_buf exit_jump;
static int output[80], used, status;
_Noreturn void orb_std_exit(int code) {
    status = code;
    longjmp(exit_jump, 1);
}

static void cb1(void) { output[used++] = 1; }
static void cb2(void) { output[used++] = 2; }
static void register_cb2(void) {
    output[used++] = 3;
    assert(test_atexit(cb2) == 0);
}
static void reenter(void) {
    output[used++] = 5;
    test_exit(77);
}

int main(void) {
    assert(test_atexit(NULL) != 0);
    assert(test_atexit(cb1) == 0);
    assert(test_atexit(register_cb2) == 0);
    orb_c_drain_exit_handlers();
    assert(used == 3 && output[0] == 3 && output[1] == 2 && output[2] == 1);
    orb_c_drain_exit_handlers();
    assert(used == 3);

    for (int i = 0; i < 32; ++i) assert(test_atexit(cb1) == 0);
    assert(test_atexit(cb2) != 0);
    orb_c_drain_exit_handlers();
    assert(used == 35);
    for (int i = 3; i < 35; ++i) assert(output[i] == 1);

    assert(test_atexit(cb2) == 0);
    if (setjmp(exit_jump) == 0) test__Exit(47);
    assert(used == 35 && status == 47);
    orb_c_drain_exit_handlers();
    assert(used == 36 && output[35] == 2);

    assert(test_atexit(cb1) == 0);
    assert(test_atexit(reenter) == 0);
    if (setjmp(exit_jump) == 0) test_exit(19);
    assert(used == 38 && output[36] == 5 && output[37] == 1 && status == 77);
    orb_c_drain_exit_handlers();
    assert(used == 38);

    assert(test_atexit(cb2) == 0);
    if (setjmp(exit_jump) == 0) test_exit(23);
    assert(used == 39 && output[38] == 2 && status == 23);
}
