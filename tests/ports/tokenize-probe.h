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
static int c_reentrant_tokenize_probe(void) {
    char a[] = "#,one;two,three!#";
    char b[] = "#/north//south!#";
    char legacy[] = "old:new";
    char *a_pos, *b_pos;
    if (strtok(legacy, ":") != legacy) return 0;
    if (strtok_r(a + 1, ",;", &a_pos) != a + 2 || strcmp(a + 2, "one") ||
        strtok_r(b + 1, "/", &b_pos) != b + 2 || strcmp(b + 2, "north") ||
        strtok_r(0, ",", &a_pos) != a + 6 || strcmp(a + 6, "two") ||
        strtok(0, ":") != legacy + 4 || strcmp(legacy + 4, "new") ||
        strtok_r(0, "/!", &b_pos) != b + 9 || strcmp(b + 9, "south") ||
        strtok_r(0, "!", &a_pos) != a + 10 || strcmp(a + 10, "three")) return 0;
    /* '#' follows the last separator in each buffer; use it to finish. */
    return !strtok_r(0, "#", &a_pos) && !strtok_r(0, "#", &b_pos) &&
           a[0] == '#' && a[16] == '#' && b[0] == '#' && b[15] == '#' &&
           !strtok(0, ":");
}

#endif
