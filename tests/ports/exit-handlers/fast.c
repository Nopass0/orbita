#include "orbita.h"
#include <stdlib.h>

#define LOG(text) ((void)orb_stdout_ascii(text, sizeof(text) - 1u))

static void forbidden(void) { LOG("exit-fast: unexpected callback"); }

int orb_app_main(void) {
    if (atexit(forbidden) != 0) return 90;
    LOG("exit-fast: calling _Exit");
    _Exit(29);
}
