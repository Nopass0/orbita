#ifndef ORBITA_TOKENIZE_PROBE_H
#define ORBITA_TOKENIZE_PROBE_H

#include <string.h>

static int c_tokenize_probe(void) {
    char route[] = ",,alpha;beta,,gamma";
    char replacement[] = "left/right";
    char high[] = {(char)0xe9, 'x', (char)0xe9, 'y', 0};
    const char high_delim[] = {(char)0xe9, 0};
    char *t = strtok(route, ",;");
    if (t != route + 2 || strcmp(t, "alpha") || route[0] != ',' || route[7] != 0) return 0;
    t = strtok(0, ",");
    if (t != route + 8 || strcmp(t, "beta") || route[12] != 0 || route[13] != ',') return 0;
    t = strtok(replacement, "/");
    if (t != replacement || strcmp(t, "left")) return 0;
    t = strtok(0, "");
    if (t != replacement + 5 || strcmp(t, "right") || strtok(0, ",") != 0) return 0;
    t = strtok(high, high_delim);
    if (t != high + 1 || t[0] != 'x' || t[1] != 0) return 0;
    t = strtok(0, high_delim);
    return t == high + 3 && t[0] == 'y' && t[1] == 0 && strtok(0, high_delim) == 0;
}
#endif
