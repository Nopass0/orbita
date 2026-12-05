#include "sort-probe.h"

static unsigned calls;

static int compare_byte(const void *a, const void *b) {
    ++calls;
    return (int)*(const unsigned char *)a - (int)*(const unsigned char *)b;
}

int main(void) {
    if (!sort_probe()) return 1;
    unsigned char data[257];
    const unsigned char target = 155;
    qsort(data, 0, sizeof data[0], compare_byte);
    qsort(data, 2, 0, compare_byte);
    qsort(data, SIZE_MAX, 2, compare_byte);
    if (bsearch(&target, data, 0, 1, compare_byte) != NULL ||
        bsearch(&target, data, 2, 0, compare_byte) != NULL ||
        bsearch(&target, data, SIZE_MAX, 2, compare_byte) != NULL || calls) return 2;

    for (size_t run = 0; run < 16; ++run) {
        unsigned histogram[256] = {0};
        for (size_t i = 0; i < sizeof data; ++i) {
            data[i] = (unsigned char)((i * (run * 2 + 1) + run * 13) % 197);
            ++histogram[data[i]];
        }
        qsort(data, sizeof data, 1, compare_byte);
        for (size_t i = 0; i < sizeof data; ++i) {
            if (!histogram[data[i]] || (i && data[i - 1] > data[i])) return 3;
            --histogram[data[i]];
        }
        for (size_t i = 0; i < 256; ++i) if (histogram[i]) return 4;
        if (!bsearch(&target, data, sizeof data, 1, compare_byte)) return 5;
        const unsigned char absent = 255;
        if (bsearch(&absent, data, sizeof data, 1, compare_byte)) return 6;
    }
    return 0;
}
