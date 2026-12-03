#include "orbita.h"

int orb_app_main(void) {
    static const char line[] = "c-sdk smoke: native freestanding C";
    return orb_stdout_ascii(line, sizeof line - 1) == 0 ? 23 : 1;
}
