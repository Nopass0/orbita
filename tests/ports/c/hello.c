#include "orbita.h"

/* Exercise signed counts and full binary transfers before returning the
 * distinguished guest success exit code. Each error has a separate code. */
int orb_app_main(void) {
    static const char line[] = "c-sdk smoke: native freestanding C";
    static const char files_ok[] = "c-sdk fs smoke: binary roundtrip, short buffer, empty and missing";
    static const char path[] = "/home/c-sdk-roundtrip.bin";
    static const char missing[] = "/home/c-sdk-absent-fixture.bin";
    static const unsigned char sample[] = {0x41, 0x00, 0xfe, 0x0a};
    unsigned char one = 0xa5;
    unsigned char result[sizeof sample] = {0};

    if (orb_stdout_ascii(line, sizeof line - 1) != 0 ||
        orb_fs_write(path, sizeof path - 1, sample, sizeof sample) != ORB_FS_OK) {
        return 1;
    }
    if (orb_fs_read_into(path, sizeof path - 1, &one, 1) != -ORB_FS_BUFFER_TOO_SMALL ||
        one != 0xa5 || orb_fs_read_into(path, sizeof path - 1, result, sizeof result) != (int64_t)sizeof result) {
        return 2;
    }
    for (size_t i = 0; i < sizeof sample; ++i) {
        if (sample[i] != result[i]) {
            return 3;
        }
    }
    if (orb_fs_write(path, sizeof path - 1, NULL, 0) != ORB_FS_OK ||
        orb_fs_read_into(path, sizeof path - 1, NULL, 0) != 0 ||
        orb_fs_read_into(missing, sizeof missing - 1, result, sizeof result) != -ORB_FS_NOT_FOUND ||
        orb_fs_read_into(NULL, 0, NULL, 0) != -ORB_FS_INVALID_ARGUMENT) {
        return 4;
    }

    return orb_stdout_ascii(files_ok, sizeof files_ok - 1) == 0 ? 23 : 5;
}
