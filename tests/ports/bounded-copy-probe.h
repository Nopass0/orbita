#ifndef ORBITA_TEST_BOUNDED_COPY_H
#define ORBITA_TEST_BOUNDED_COPY_H

static int c_bounded_copy_probe(void) {
    char copy[] = "L.....R";
    const char *wide = "\xff" "ab";
    if (strlcpy(copy + 1, wide, 3) != 3 ||
        memcmp(copy, "L\xff" "a\0..R", sizeof copy) != 0)
        return 0;
    if (strlcpy(copy + 1, wide, 5) != 3 ||
        memcmp(copy, "L\xff" "ab\0.R", sizeof copy) != 0)
        return 0;

    char joined[] = "La\0...R";
    if (strlcat(joined + 1, "bcdef", 5) != 6 ||
        memcmp(joined, "Labcd\0R", sizeof joined) != 0)
        return 0;
    char no_end[] = "Labc\0R";
    if (strlcat(no_end + 1, "XY", 3) != 5 ||
        memcmp(no_end, "Labc\0R", sizeof no_end) != 0)
        return 0;
    return strlcpy(no_end + sizeof no_end, "a", 0) == 1 &&
        strlcat(no_end + sizeof no_end, "a", 0) == 1;
}

#endif
