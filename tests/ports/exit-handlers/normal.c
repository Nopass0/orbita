#include "orbita.h"
#include <stdlib.h>

#define LOG(text) ((void)orb_stdout_ascii(text, sizeof(text) - 1u))

static void oldest(void) { LOG("exit-c: oldest"); }
static void newest(void) { LOG("exit-c: newest"); }
static void install(void) {
    LOG("exit-c: install");
    if (atexit(newest) != 0) _Exit(91);
}

int orb_app_main(void) {
    if (atexit(oldest) != 0 || atexit(install) != 0) return 90;
    LOG("exit-c: returning");
    return 23;
}
