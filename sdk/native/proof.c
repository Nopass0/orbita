#include <orbita.h>

int orb_app_main(void) {
    const char line[] = "Hello from native C";
    if (orb_stdout_ascii(line, sizeof line - 1)) return 1;
    return 6 * 7;
}
