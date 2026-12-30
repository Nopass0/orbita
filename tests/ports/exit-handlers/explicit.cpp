#include "orbita.h"
#include <stdlib.h>

#define LOG(text) ((void)orb_stdout_ascii(text, sizeof(text) - 1u))

struct Lifetime {
    Lifetime() { LOG("exit-cpp: construct"); }
    ~Lifetime() { LOG("exit-cpp: destroy"); }
};

static Lifetime lifetime;

static void oldest() { LOG("exit-cpp: oldest"); }
static void reenter() {
    LOG("exit-cpp: reenter");
    exit(27);
}

extern "C" int orb_app_main() {
    if (atexit(oldest) != 0 || atexit(reenter) != 0) return 90;
    LOG("exit-cpp: calling exit");
    exit(93);
}
