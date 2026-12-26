/* Exercise the SDK's UTF-16/32 conversions against exact ASCII expectations. */
#include <assert.h>
#include <errno.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

size_t orb_test_mbrtoc16(uint16_t *, const char *, size_t, mbstate_t *);
size_t orb_test_mbrtoc32(uint32_t *, const char *, size_t, mbstate_t *);
size_t orb_test_c16rtomb(char *, uint16_t, mbstate_t *);
size_t orb_test_c32rtomb(char *, uint32_t, mbstate_t *);

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

int main(void) {
    mbstate_t state;
    memset(&state, 0, sizeof state);
    uint16_t c16 = 0;
    uint32_t c32 = 0;
    char out[8];
    assert(orb_test_mbrtoc16(&c16, "A", 1, &state) == 1 && c16 == 'A');
    assert(orb_test_mbrtoc32(&c32, "B", 1, &state) == 1 && c32 == 'B');
    assert(orb_test_mbrtoc16(&c16, "", 1, &state) == 0 && c16 == 0);
    assert(orb_test_mbrtoc32(&c32, "A", 0, &state) == (size_t)-2);
    error_slot = 0;
    assert(orb_test_mbrtoc16(&c16, "\x80", 1, &state) == (size_t)-1 && error_slot != 0);
    assert(orb_test_c16rtomb(out, 'Z', &state) == 1 && out[0] == 'Z');
    assert(orb_test_c32rtomb(out, 0x40, &state) == 1 && out[0] == '@');
    error_slot = 0;
    assert(orb_test_c32rtomb(out, 0x100, &state) == (size_t)-1 && error_slot != 0);
    printf("C uchar: UTF-16/32 ASCII conversions and errors checked\n");
    return 0;
}
