#ifndef ORBITA_BYTE_CASE_PROBE_H
#define ORBITA_BYTE_CASE_PROBE_H

#include <strings.h>

static int c_byte_case_probe(void) {
    const char raw_left[] = {'A', (char)0xe9, 'Z'};
    const char raw_right[] = {'a', (char)0xe9, 'y'};
    const char high[] = {(char)0xe9, 0};
    const char lower_high[] = {(char)0xa7, 0};
    return strcasecmp("OrBiTa", "orbITA") == 0 &&
           strcasecmp("a", "AB") < 0 &&
           strcasecmp(high, lower_high) > 0 &&
           strncasecmp(raw_left, raw_right, 0) == 0 &&
           strncasecmp(raw_left, raw_right, 2) == 0 &&
           strncasecmp(raw_left, raw_right, sizeof raw_left) > 0 &&
           strncasecmp("", "", 16) == 0;
}

#endif
