#include "sort-probe.h"

static unsigned calls;

static int compare_byte(const void *a, const void *b) {
    ++calls;
    return (int)*(const unsigned char *)a - (int)*(const unsigned char *)b;
}

/* All short ternary arrays, with separately identifiable payloads. The
 * comparator is intentionally sensitive to the alignment of real records. */
typedef struct {
    uint64_t key;
    uint64_t token;
    uint64_t marker;
} AlignedRecord;

static int compare_record(const void *a, const void *b) {
    const AlignedRecord *first = a;
    const AlignedRecord *second = b;
    return first->key < second->key ? INT_MIN :
        first->key > second->key ? INT_MAX : 0;
}

static int check_short_arrays(void) {
    const uint64_t before = UINT64_C(0x1122334455667788);
    const uint64_t after = UINT64_C(0x8877665544332211);
    for (size_t length = 0, combinations = 1; length <= 7; ++length, combinations *= 3) {
        for (size_t choice = 0; choice < combinations; ++choice) {
            struct {
                uint64_t before;
                AlignedRecord records[7];
                uint64_t after;
            } data = {.before = before, .after = after};
            unsigned histogram[3] = {0};
            uint64_t original[7] = {0};
            size_t rest = choice;
            for (size_t j = 0; j < 7; ++j) {
                const uint64_t key = j < length ? rest % 3 : UINT64_MAX;
                rest /= 3;
                data.records[j] = (AlignedRecord){key, j, before ^ j};
                original[j] = key;
                if (j < length) ++histogram[key];
            }
            qsort(data.records, length, sizeof data.records[0], compare_record);
            if (data.before != before || data.after != after) return 7;
            unsigned seen = 0;
            for (size_t j = 0; j < length; ++j) {
                const AlignedRecord *record = &data.records[j];
                if (record->token >= length || record->marker != (before ^ record->token) ||
                    record->key != original[record->token] ||
                    (j && data.records[j - 1].key > record->key) ||
                    (seen & (1u << record->token))) return 8;
                seen |= 1u << record->token;
            }
            if (seen != (1u << length) - 1u) return 9;
            for (size_t j = length; j < 7; ++j)
                if (data.records[j].key != UINT64_MAX || data.records[j].token != j ||
                    data.records[j].marker != (before ^ j)) return 10;
            for (uint64_t key = 0; key <= 3; ++key) {
                const AlignedRecord probe = {key, 0, 0};
                const AlignedRecord *found = bsearch(&probe, data.records, length,
                    sizeof data.records[0], compare_record);
                if (key == 3 || histogram[key] == 0) {
                    if (found) return 11;
                } else {
                    size_t j = 0;
                    while (j < length && found != &data.records[j]) ++j;
                    if (j == length || found->key != key) return 12;
                }
            }
        }
    }
    return 0;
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
    return check_short_arrays();
}
