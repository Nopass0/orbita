#ifndef ORBITA_TEST_EMPTY_FIELDS_H
#define ORBITA_TEST_EMPTY_FIELDS_H

static int c_empty_fields_probe(void) {
    char input[] = ":x::";
    char second[] = "a,b";
    char none[] = "";
    char *cursor = input;
    char *other = second;
    if (strsep(&cursor, ":") != input || input[0] != '\0' || cursor != input + 1)
        return 0;
    if (strsep(&other, ",") != second || other != second + 2 || second[1] != '\0')
        return 0;
    if (strsep(&cursor, ":") != input + 1 || strcmp(input + 1, "x") ||
        cursor != input + 3)
        return 0;
    if (strsep(&cursor, ":") != input + 3 || input[3] != '\0' ||
        strsep(&cursor, ":") != input + 4 || cursor != NULL ||
        strsep(&cursor, ":") != NULL)
        return 0;
    return strsep(&other, "") == second + 2 && other == NULL &&
        (other = none, strsep(&other, ":") == none && other == NULL);
}

#endif
