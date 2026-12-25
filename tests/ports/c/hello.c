#include "orbita.h"
#include <string.h>
#include <ctype.h>
#include <stdlib.h>
#include <errno.h>
#include <limits.h>
#include <stdlib.h>
#include "../sort-probe.h"
#include "../rand-probe.h"
#include "../entropy-probe.h"
#include "../time-probe.h"
#include "../time-monotonic-probe.h"
#include "../int-arithmetic-probe.h"
#include "../intmax-probe.h"
#include "../ato-probe.h"
#include "../mbascii-probe.h"
#include "../wchar-probe.h"
#include "../wctype-probe.h"
#include "../locale-probe.h"
#include "../wide-integer-probe.h"
#include "../stdio-probe.h"
#include "../stdio-write-probe.h"
#include "../stdio-format-probe.h"
#include "../stdio-print-probe.h"
#include "../copy-concat-probe.h"
#include "../memccpy-probe.h"
#include "../memset-explicit-probe.h"
#include "../string-alloc-probe.h"
#include "../c-locale-probe.h"
#include "../tokenize-probe.h"
#include "../empty-fields-probe.h"
#include "../bounded-copy-probe.h"
#include "../byte-search-probe.h"
#include "../heap-requests-probe.h"
#include "../byte-case-probe.h"
#include "../byte-copy-end-probe.h"
#include "../math-probe.h"
#include "../math-extra-probe.h"
#include "../posix-fs-probe.h"
#include "../assert-mode-probe.h"
#include "../fenv-probe.h"
#include "../math-transcendental-probe.h"
#include "../math-long-double-probe.h"
#include "../complex-probe.h"
#include "../threads-probe.h"
#include <unistd.h>
#include <dirent.h>
#include <sys/stat.h>
#include "../atomic-probe.h"
#include "../uchar-probe.h"
#include "../scanf-probe.h"
#include "../wchar-io-probe.h"
#include "../wchar-format-probe.h"
#include "../setjmp-probe.h"
#include "../strtod-probe.h"
#include "../stat-probe.h"
#include "../path-stdio-probe.h"

/* Leave open tokens on purpose so the next ring-3 app can verify cleanup. */
static int check_descriptor_lifecycle(void) {
    static const char path[] = "/home/fd-c-proof.bin";
    static const char token_path[] = "/home/fd-c-token.bin";
    static const char missing[] = "/home/fd-absent-fixture";
    static const char ok[] = "c-sdk fd: exact chunks, EOF and descriptor limit";
    static const unsigned char expected[] = {0x61, 0, 0xff, 0x32, 0x7f};
    unsigned char out[sizeof expected] = {0};
    if (orb_fs_write(path, sizeof path - 1, expected, sizeof expected) != ORB_FS_OK ||
        orb_fd_open_read(missing, sizeof missing - 1) != -ORB_FS_NOT_FOUND) return 11;
    const int64_t first = orb_fd_open_read(path, sizeof path - 1);
    const int64_t second = orb_fd_open_read(path, sizeof path - 1);
    if (first <= 0 || second <= 0 || first == second) return 12;
    if (orb_fd_read((uint64_t)first, NULL, 0) != 0 ||
        orb_fd_read((uint64_t)first, NULL, 1) != -ORB_FS_INVALID_ARGUMENT ||
        orb_fd_read((uint64_t)first, out, 2) != 2 ||
        orb_fd_read((uint64_t)first, out + 2, sizeof out - 2) != 3 ||
        memcmp(out, expected, sizeof expected) != 0 ||
        orb_fd_read((uint64_t)first, out, sizeof out) != 0 ||
        orb_fd_read((uint64_t)second, out, 1) != 1 || out[0] != expected[0]) return 13;
    if (orb_fd_close((uint64_t)first) != 0 ||
        orb_fd_read((uint64_t)first, out, 1) != -ORB_FS_BAD_DESCRIPTOR ||
        orb_fd_close((uint64_t)first) != -ORB_FS_BAD_DESCRIPTOR) return 14;
    for (int i = 1; i < 16; ++i) {
        if (orb_fd_open_read(path, sizeof path - 1) <= 0) return 15;
    }
    if (orb_fd_open_read(path, sizeof path - 1) != -ORB_FS_DESCRIPTOR_LIMIT ||
        orb_fs_write(token_path, sizeof token_path - 1, &second, sizeof second) != ORB_FS_OK ||
        orb_stdout_ascii(ok, sizeof ok - 1) != 0) return 16;
    return 0;
}

/* Exercise signed counts and full binary transfers before returning the
 * distinguished guest success exit code. Each error has a separate code. */
int orb_app_main(void) {
    static const char integer_ok[] = "c-sdk stdlib: C locale base detection, limits and end pointers";
    char *integer_end = 0;
    errno = EDOM;
    if (strtol(" -0x2a!", &integer_end, 0) != -42 || *integer_end != '!' || errno != EDOM ||
        strtoul("-1", &integer_end, 10) != ULONG_MAX || *integer_end != 0 || errno != EDOM ||
        strtoll("-9223372036854775808!", &integer_end, 10) != LLONG_MIN ||
        *integer_end != '!' || errno != EDOM ||
        strtoull("18446744073709551616001?", &integer_end, 10) != ULLONG_MAX ||
        *integer_end != '?' || errno != ERANGE ||
        orb_stdout_ascii(integer_ok, sizeof integer_ok - 1) != 0) return 19;

    static const char mbascii_ok[] = "c-sdk stdlib: fixed-C-locale wide conversion";
    if (!mbascii_probe() || orb_stdout_ascii(mbascii_ok, sizeof mbascii_ok - 1) != 0) return 72;
    static const char restartable_ok[] = "c-sdk wchar: restartable ASCII conversion";
    if (!restartable_probe() || orb_stdout_ascii(restartable_ok, sizeof restartable_ok - 1) != 0) return 83;
    static const char restartable_strings_ok[] = "c-sdk wchar: restartable ASCII strings";
    if (!restartable_strings_probe() || orb_stdout_ascii(restartable_strings_ok, sizeof restartable_strings_ok - 1) != 0) return 84;
    static const char wchar_ok[] = "c-sdk wchar: ASCII byte, wide strings and bounded searches";
    if (!wchar_probe() || orb_stdout_ascii(wchar_ok, sizeof wchar_ok - 1) != 0) return 73;
    static const char wide_collation_ok[] = "c-sdk wchar: fixed C collation and exact wide keys";
    if (!wchar_collation_probe() || orb_stdout_ascii(wide_collation_ok, sizeof wide_collation_ok - 1) != 0) return 85;
    static const char wide_tokens_ok[] = "c-sdk wchar: interleaved token cursors and variable separators";
    if (!wchar_token_probe() || orb_stdout_ascii(wide_tokens_ok, sizeof wide_tokens_ok - 1) != 0) return 86;
    static const char wchar_write_ok[] = "c-sdk wchar: guarded copy, concat and overlap";
    if (!wchar_write_probe() || orb_stdout_ascii(wchar_write_ok, sizeof wchar_write_ok - 1) != 0) return 74;
    static const char wctype_ok[] = "c-sdk wctype: fixed ASCII classes and case mapping";
    if (!wctype_probe() || orb_stdout_ascii(wctype_ok, sizeof wctype_ok - 1) != 0) return 75;
    static const char wctype_descriptor_ok[] = "c-sdk wctype: named ASCII descriptors";
    if (!wctype_descriptor_probe() || orb_stdout_ascii(wctype_descriptor_ok,
            sizeof wctype_descriptor_ok - 1) != 0) return 76;
    static const char locale_ok[] = "c-sdk locale: fixed C categories and formatting conventions";
    if (!test_c_locale() || orb_stdout_ascii(locale_ok, sizeof locale_ok - 1) != 0) return 77;
    static const char wide_integer_ok[] = "c-sdk wchar: integer bases, boundaries and end pointers";
    if (!wide_integer_probe() || orb_stdout_ascii(wide_integer_ok, sizeof wide_integer_ok - 1) != 0) return 78;
    static const char atoi_ok[] = "c-sdk stdlib: shorthand decimal conversions";
    if (!decimal_ato_probe() || orb_stdout_ascii(atoi_ok, sizeof atoi_ok - 1) != 0) return 71;

    static const char copy_ok[] = "c-sdk string: copy, padding and bounded concatenation";
    errno = EDOM;
    if (!orb_test_copy_concat() || errno != EDOM ||
        orb_stdout_ascii(copy_ok, sizeof copy_ok - 1) != 0) return 20;

    static const char collation_ok[] = "c-sdk string: C locale collation and length-only transform";
    errno = EDOM;
    if (!c_locale_collation_probe() || errno != EDOM ||
        orb_stdout_ascii(collation_ok, sizeof collation_ok - 1) != 0) return 21;

    static const char tokenize_ok[] = "c-sdk string: in-place tokenization and sequence reset";
    if (!c_tokenize_probe() || errno != EDOM ||
        orb_stdout_ascii(tokenize_ok, sizeof tokenize_ok - 1) != 0) return 24;
    static const char case_ok[] = "c-sdk strings: case comparison in the C locale";
    if (!c_byte_case_probe() || errno != EDOM ||
        orb_stdout_ascii(case_ok, sizeof case_ok - 1) != 0) return 94;
    static const char copy_end_ok[] = "c-sdk string: copy returns exact destination end";
    if (!c_byte_copy_end_probe() || errno != EDOM ||
        orb_stdout_ascii(copy_end_ok, sizeof copy_end_ok - 1) != 0) return 95;
    static const char length_ok[] = "c-sdk string: bounded byte length";
    const char bytes[] = {'a', (char)0xe9, 'b'};
    const char stopped[] = {'a', 0, 'b'};
    if (strnlen(bytes, 0) != 0 || strnlen(bytes, sizeof bytes) != sizeof bytes ||
        strnlen(stopped, 1) != 1 || strnlen(stopped, sizeof stopped) != 1 ||
        errno != EDOM || orb_stdout_ascii(length_ok, sizeof length_ok - 1) != 0) return 93;
    static const char reentrant_ok[] = "c-sdk string: independent byte token cursors";
    if (!c_reentrant_tokenize_probe() || errno != EDOM ||
        orb_stdout_ascii(reentrant_ok, sizeof reentrant_ok - 1) != 0) return 92;
    static const char fields_ok[] = "c-sdk string: split preserves empty fields";
    if (!c_empty_fields_probe() || errno != EDOM ||
        orb_stdout_ascii(fields_ok, sizeof fields_ok - 1) != 0) return 94;

    static const char bounded_copy_ok[] = "c-sdk string: size-bounded copy and append";
    if (!c_bounded_copy_probe() || errno != EDOM ||
        orb_stdout_ascii(bounded_copy_ok, sizeof bounded_copy_ok - 1) != 0) return 95;
    static const char byte_search_ok[] = "c-sdk string: reverse bytes and terminator fallback";
    if (!c_byte_search_probe() || errno != EDOM ||
        orb_stdout_ascii(byte_search_ok, sizeof byte_search_ok - 1) != 0) return 96;

    static const char sequence_ok[] = "c-sdk string: bounded binary and ASCII subsequences";
    if (!c_sequence_search_probe() || errno != EDOM ||
        orb_stdout_ascii(sequence_ok, sizeof sequence_ok - 1) != 0) return 97;

    static const char heap_requests_ok[] = "c-sdk heap: checked arrays and aligned output";
    if (!c_heap_requests_probe() ||
        orb_stdout_ascii(heap_requests_ok, sizeof heap_requests_ok - 1) != 0) return 112;

    static const char rand_ok[] = "c-sdk stdlib: seeded deterministic rand and default reset";
    errno = EDOM;
    if (!rand_probe() || errno != EDOM ||
        orb_stdout_ascii(rand_ok, sizeof rand_ok - 1) != 0) return 87;

    static const char entropy_ready[] = "c-sdk entropy: guarded getrandom and getentropy passed";
    static const char entropy_missing[] = "c-sdk entropy: kernel source unavailable";
    const int entropy = entropy_probe();
    if (entropy < 0 || (entropy ? orb_stdout_ascii(entropy_ready, sizeof entropy_ready - 1)
                               : orb_stdout_ascii(entropy_missing, sizeof entropy_missing - 1))) return 87;

    static const char delimiter_ok[] = "c-sdk string: bounded delimiter copy and untouched tail";
    errno = EDOM;
    if (!orb_memccpy_probe() || errno != EDOM ||
        orb_stdout_ascii(delimiter_ok, sizeof delimiter_ok - 1) != 0) return 90;

    static const char wipe_ok[] = "c-sdk string: explicit fill preserved";
    errno = EDOM;
    if (!orb_memset_explicit_probe() || errno != EDOM ||
        orb_stdout_ascii(wipe_ok, sizeof wipe_ok - 1) != 0) return 91;

    static const char owned_ok[] = "c-sdk string: owned duplication, ENOMEM and heap recovery";
    if (!c_string_alloc_probe() || orb_stdout_ascii(owned_ok, sizeof owned_ok - 1) != 0) return 89;

    static const char monotonic_ok[] = "c-sdk time: monotonic milliseconds advanced";
    if (!time_monotonic_probe() ||
        orb_stdout_ascii(monotonic_ok, sizeof monotonic_ok - 1) != 0) return 132;
    static const char utc_ok[] = "c-sdk time: UTC calendar and wide difference";
    if (!utc_probe() || orb_stdout_ascii(utc_ok, sizeof utc_ok - 1) != 0) return 88;
    static const char local_calendar_ok[] = "c-sdk time: local calendar, mktime and ctime";
    if (!local_calendar_probe() || orb_stdout_ascii(local_calendar_ok, sizeof local_calendar_ok - 1) != 0) return 114;
    static const char realtime_ok[] = "c-sdk time: RTC epoch seconds, C11 UTC and CLOCK_REALTIME";
    if (!realtime_probe() || orb_stdout_ascii(realtime_ok, sizeof realtime_ok - 1) != 0) return 146;
    static const char clock_resolution_ok[] = "c-sdk time: clock_getres verified";
    if (!clock_resolution_probe() ||
        orb_stdout_ascii(clock_resolution_ok, sizeof clock_resolution_ok - 1) != 0) return 151;
    static const char timespec_resolution_ok[] = "c-sdk time: timespec_getres verified";
    if (!wall_resolution_probe() ||
        orb_stdout_ascii(timespec_resolution_ok, sizeof timespec_resolution_ok - 1) != 0) return 153;
    static const char unistd_sleep_ok[] = "c-sdk unistd: sleep confirmed by monotonic ticks";
    struct timespec sleep_before, sleep_after;
    errno = EDOM;
    if (clock_gettime(CLOCK_MONOTONIC, &sleep_before) != 0 ||
        sleep(0) != 0 || sleep(1) != 0 || errno != EDOM ||
        clock_gettime(CLOCK_MONOTONIC, &sleep_after) != 0 ||
        sleep_after.tv_sec - sleep_before.tv_sec <
            (sleep_after.tv_nsec < sleep_before.tv_nsec ? 2 : 1) ||
        orb_stdout_ascii(unistd_sleep_ok, sizeof unistd_sleep_ok - 1) != 0) return 152;
    static const char calendar_text_ok[] = "c-sdk time: bounded calendar text";
    if (!calendar_text_probe() || orb_stdout_ascii(calendar_text_ok, sizeof calendar_text_ok - 1) != 0) return 93;
    static const char calendar_format_ok[] = "c-sdk time: bounded strftime subset";
    if (!calendar_format_probe() || orb_stdout_ascii(calendar_format_ok, sizeof calendar_format_ok - 1) != 0) return 94;
    static const char calendar_week_ok[] = "c-sdk time: calendar week boundaries";
    if (!calendar_week_probe() || orb_stdout_ascii(calendar_week_ok, sizeof calendar_week_ok - 1) != 0) return 111;
    static const char calendar_c_locale_ok[] = "c-sdk time: fixed C locale formats";
    if (!calendar_c_locale_probe() || orb_stdout_ascii(calendar_c_locale_ok, sizeof calendar_c_locale_ok - 1) != 0) return 113;

    static const char arithmetic_ok[] = "c-sdk stdlib: signed integer magnitude and quotient/remainder";
    errno = EDOM;
    if (!int_arithmetic_probe() || errno != EDOM ||
        orb_stdout_ascii(arithmetic_ok, sizeof arithmetic_ok - 1) != 0) return 17;

    static const char math_ok[] = "c-sdk math: rounding, remainder, root and classes";
    if (!fenv_probe() || math_probe() != 0 || orb_stdout_ascii(math_ok, sizeof math_ok - 1) != 0) return 116;

    static const char math_extra_ok[] = "c-sdk math: decomposition, gamma, error function and fused operations";
    if (math_extra_probe() != 0
        || orb_stdout_ascii(math_extra_ok, sizeof math_extra_ok - 1) != 0) return 153;
    static const char assert_mode_ok[] = "c-sdk assert: repeated inclusion and NDEBUG";
    if (!assert_mode_probe()
        || orb_stdout_ascii(assert_mode_ok, sizeof assert_mode_ok - 1) != 0) return 232;
    static const char posix_fs_ok[] = "c-sdk posix: symlink, readlink, truncate, fsync and at paths";
    const int posix_fs_status = posix_fs_probe();
    if (posix_fs_status != 0) return 160 + posix_fs_status;
    if (orb_fd_available() && orb_stdout_ascii(posix_fs_ok, sizeof posix_fs_ok - 1) != 0) return 155;
    static const char math_transcendental_ok[] = "c-sdk math transcendental: exp, log, pow and trig";
    if (!math_transcendental_probe()
        || orb_stdout_ascii(math_transcendental_ok, sizeof math_transcendental_ok - 1) != 0) return 126;

    static const char math_long_double_ok[] = "c-sdk math long double: x87 extended rounding and functions";
    if (!math_long_double_probe()
        || orb_stdout_ascii(math_long_double_ok, sizeof math_long_double_ok - 1) != 0) return 127;

    static const char complex_ok[] = "c-sdk complex: arithmetic, magnitude and transcendental core";
    if (!complex_probe() || orb_stdout_ascii(complex_ok, sizeof complex_ok - 1) != 0) return 128;

    static const char threads_ok[] = "c-sdk threads: cooperative create, join, mutex, condvar and once";
    if (!threads_probe() || orb_stdout_ascii(threads_ok, sizeof threads_ok - 1) != 0) return 129;

    static const char unistd_ok[] = "c-sdk unistd: descriptor read, seek, close and access";
    if (orb_fd_available()) {
        const char unistd_path[] = "/home/c-sdk-unistd.bin";
        const unsigned char payload[] = {1, 2, 3, 4, 5};
        if (orb_fs_write(unistd_path, sizeof unistd_path - 1, payload, sizeof payload) != ORB_FS_OK) return 132;
        const int descriptor = (int)orb_fd_open_read(unistd_path, sizeof unistd_path - 1);
        if (descriptor <= 0) return 133;
        unsigned char bytes[5] = {0};
        if (read(descriptor, bytes, 2) != 2 || bytes[0] != 1 || bytes[1] != 2) return 134;
        if (lseek(descriptor, 3, SEEK_SET) != 3) return 135;
        if (read(descriptor, bytes, sizeof bytes) != 2 || bytes[0] != 4 || bytes[1] != 5) return 136;
        if (close(descriptor) != 0 || close(descriptor) != -1) return 137;
        if (access(unistd_path, F_OK) != 0 || access("/home/missing-unistd", F_OK) != -1) return 138;
        if (getpid() <= 0 || isatty(0) != 0 || sleep(0) != 0) return 139;
        struct stat st;
        const char *dest = "/home/c-sdk-renamed.bin";
        if (rename(unistd_path, dest) || chmod(dest, 0600) || stat(dest, &st)
            || !S_ISREG(st.st_mode) || (st.st_mode & 0777) != 0600 || st.st_size != 5
            || remove(dest) || stat(dest, &st) != -1 || errno != ENOENT) return 147;
        if (setenv("ORB_TEST", "first", 1) || setenv("ORB_TEST", "second", 0)
            || !getenv("ORB_TEST") || strcmp(getenv("ORB_TEST"), "first")
            || unsetenv("ORB_TEST") || getenv("ORB_TEST")) return 148;
        struct dirent **names;
        int n = scandir("/", &names, NULL, alphasort);
        if (n <= 0) return 149;
        for (int i = 1; i < n; ++i)
            if (strcmp(names[i-1]->d_name, names[i]->d_name) > 0) return 150;
        while (n) free(names[--n]);
        free(names);
        wchar_t wide[4], *copy = wcsdup(L"abc");
        if (!copy || wcsnlen(copy, 2) != 2 || wcpcpy(wide, copy) != wide + 3
            || wcscmp(wide, copy) || wcpncpy(wide, L"x", 4) != wide + 1
            || wide[1] || wide[2] || wide[3]) return 151;
        free(copy);
        static const char adapters[] = "c-sdk: stat, rename, environment, scandir and wide copies";
        if (orb_stdout_ascii(adapters, sizeof adapters - 1)) return 152;
        if (orb_stdout_ascii(unistd_ok, sizeof unistd_ok - 1) != 0) return 140;
    }

    static const char dirent_ok[] = "c-sdk dirent: directory stream and entry types";
    {
        DIR *directory = opendir("/");
        if (directory == NULL) return 141;
        int saw_file = 0, saw_dir = 0;
        struct dirent *entry;
        while ((entry = readdir(directory)) != NULL) {
            if (entry->d_type == DT_REG) saw_file = 1;
            if (entry->d_type == DT_DIR) saw_dir = 1;
        }
        const long end = telldir(directory);
        rewinddir(directory);
        if (telldir(directory) != 0 || readdir(directory) == NULL) return 142;
        seekdir(directory, end);
        if (readdir(directory) != NULL) return 143;
        if (closedir(directory) != 0 || !saw_file || !saw_dir) return 144;
        if (opendir("/home/missing-dirent") != NULL) return 145;
        if (orb_stdout_ascii(dirent_ok, sizeof dirent_ok - 1) != 0) return 146;
    }
    static const char sleep_ok[] = "c-sdk threads: sleep observed elapsed ticks";
    static const char sleep_unavailable[] = "c-sdk threads: sleep reported unavailable clock";
    if (thread_sleep_result == 0) {
        if (orb_stdout_ascii(sleep_ok, sizeof sleep_ok - 1) != 0) return 129;
    } else if (orb_stdout_ascii(sleep_unavailable, sizeof sleep_unavailable - 1) != 0) {
        return 129;
    }

    static const char atomics_ok[] = "c-sdk atomics: load, exchange, CAS, fetch and flag";
    if (!atomic_probe() || orb_stdout_ascii(atomics_ok, sizeof atomics_ok - 1) != 0) return 130;

    static const char uchar_ok[] = "c-sdk uchar: UTF-16 and UTF-32 ASCII conversions";
    if (!uchar_probe() || orb_stdout_ascii(uchar_ok, sizeof uchar_ok - 1) != 0) return 131;

    static const char scanf_ok[] = "c-sdk scanf: integers, scansets, %n and file stream";
    if (scanf_probe() != 0 || orb_stdout_ascii(scanf_ok, sizeof scanf_ok - 1) != 0) return 121;

    static const char wchar_io_ok[] = "c-sdk wchar io: byte streams, pushback and EOF";
    if (!wchar_io_probe() || orb_stdout_ascii(wchar_io_ok, sizeof wchar_io_ok - 1) != 0) return 122;

    static const char wprintf_ok[] = "c-sdk wprintf: wide formatting and stream output";
    if (!wchar_format_probe() || orb_stdout_ascii(wprintf_ok, sizeof wprintf_ok - 1) != 0) return 123;

    static const char setjmp_ok[] = "c-sdk setjmp/signal: non-local jumps and synchronous handlers";
    if (!setjmp_probe() || orb_stdout_ascii(setjmp_ok, sizeof setjmp_ok - 1) != 0) return 124;

    static const char strtod_ok[] = "c-sdk strtod: decimal, hex, end pointer and range";
    if (!strtod_probe() || orb_stdout_ascii(strtod_ok, sizeof strtod_ok - 1) != 0) return 125;

    static const char intmax_ok[] = "c-sdk inttypes: greatest-width conversion and arithmetic";
    if (!intmax_probe() || orb_stdout_ascii(intmax_ok, sizeof intmax_ok - 1) != 0) return 22;

    static const char sort_ok[] = "c-sdk stdlib: generic sort and binary search";
    if (!sort_probe() || orb_stdout_ascii(sort_ok, sizeof sort_ok - 1) != 0) return 18;

    static const char line[] = "c-sdk smoke: native freestanding C";
    static const char files_ok[] = "c-sdk fs smoke: binary roundtrip, short buffer, empty and missing";
    static const char strings_ok[] = "c-sdk string smoke: copy, overlapping move, fill and compare";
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
    struct orb_stat info;
    static const char home[] = "/home";
    if (orb_std_stat(path, sizeof path - 1, &info) != 0 || info.kind != 0
        || info.size != sizeof sample || (info.mode & 0777) != 0644) return 117;
    if (orb_std_stat(home, sizeof home - 1, &info) != 0 || info.kind != 1
        || info.size != 0) return 118;
    if (orb_std_chmod(path, sizeof path - 1, 0400) != 0
        || orb_std_stat(path, sizeof path - 1, &info) != 0 || (info.mode & 0777) != 0400
        || orb_std_chmod(path, sizeof path - 1, 0644) != 0) return 119;
    if (orb_std_stat(path, sizeof path - 1, NULL) != -ORB_FS_INVALID_ARGUMENT
        || orb_std_stat(missing, sizeof missing - 1, &info) != -ORB_FS_NOT_FOUND) return 119;
    static const char stat_ok[] = "c-sdk fs stat: exact size, directory kind and errors";
    if (orb_stdout_ascii(stat_ok, sizeof stat_ok - 1) != 0) return 120;

    if (orb_fs_write(path, sizeof path - 1, NULL, 0) != ORB_FS_OK ||
        orb_fs_read_into(path, sizeof path - 1, NULL, 0) != 0 ||
        orb_fs_read_into(missing, sizeof missing - 1, result, sizeof result) != -ORB_FS_NOT_FOUND ||
        orb_fs_read_into(NULL, 0, NULL, 0) != -ORB_FS_INVALID_ARGUMENT) {
        return 4;
    }

    unsigned char shifted[] = {1, 2, 3, 4, 5};
    static const unsigned char right[] = {1, 1, 2, 3, 4};
    static const unsigned char left[] = {1, 2, 3, 4, 4};
    if (memmove(shifted + 1, shifted, 4) != shifted + 1 ||
        memcmp(shifted, right, sizeof right) != 0 ||
        memmove(shifted, shifted + 1, 4) != shifted ||
        memcmp(shifted, left, sizeof left) != 0 ||
        memmove(shifted, shifted, sizeof shifted) != shifted) {
        return 5;
    }
    if (memset(shifted + 1, 0x1ff, 3) != shifted + 1 ||
        shifted[0] != 1 || shifted[4] != 4 || shifted[1] != 0xff ||
        shifted[2] != 0xff || shifted[3] != 0xff ||
        memcpy(result, sample, sizeof sample) != result ||
        memcmp(result, sample, sizeof sample) != 0 ||
        memcmp(shifted + 1, sample, 1) <= 0 ||
        memcmp(sample, shifted + 1, 1) >= 0 ||
        memcmp(result, shifted, 0) != 0 || strlen("") != 0 ||
        strlen(line) != sizeof line - 1) {
        return 6;
    }

    static const char word[] = "ababa";
    static const char high[] = {(char)0x80, 0};
    if (memchr(sample, 0, sizeof sample) != sample + 1 ||
        memchr(sample, 0xff, sizeof sample) != NULL ||
        strcmp(high, "z") <= 0 || strncmp(word, "abacus", 3) != 0 ||
        strchr(word, 0) != word + 5 || strrchr(word, 'b') != word + 3 ||
        strspn(word, "ab") != 5 || strcspn(word, "x") != 5 ||
        strpbrk(word, "xzb") != word + 1 || strstr(word, "bab") != word + 1 ||
        strstr(word, "") != word || strstr(word, "baba!") != NULL) return 8;
    static const char search_ok[] = "c-sdk libc search: bounded bytes, strings and sets";
    const volatile int letter = 'F', high_byte = 0xfe;
    if (!isxdigit(letter) || !isupper(letter) || tolower(letter) != 'f' ||
        !islower(tolower(letter)) || !isblank('\t') || isblank('\n') ||
        !isspace('\n') || !iscntrl(0x7f) || isprint(0x7f) ||
        !isgraph('!') || !ispunct('!') || !isalnum('0') || !isdigit('0') ||
        isalpha(high_byte) || toupper(high_byte) != high_byte || tolower(-1) != -1) return 9;
    static const char ctype_ok[] = "c-sdk ctype: C locale bytes and case";
    static const char errno_path[] = "/home/c-errno.bin";
    static const char errno_missing[] = "/home/c-errno-missing";
    const unsigned char errno_data[] = {0x00, 0xaa, 0x08};
    unsigned char errno_out[sizeof errno_data] = {0xff, 0xff, 0xff};
    errno = EDOM;
    if (orb_write_file(errno_path, sizeof errno_path - 1, errno_data, sizeof errno_data) != 0 ||
        errno != EDOM ||
        orb_read_file(errno_path, sizeof errno_path - 1, errno_out, 1) != -1 ||
        errno != ERANGE || errno_out[0] != 0xff ||
        orb_read_file(errno_path, sizeof errno_path - 1, errno_out, sizeof errno_out) != sizeof errno_out ||
        errno != ERANGE || memcmp(errno_data, errno_out, sizeof errno_data) != 0 ||
        orb_read_file(errno_missing, sizeof errno_missing - 1, errno_out, sizeof errno_out) != -1 ||
        errno != ENOENT || strcmp(strerror(errno), "File not found") != 0 ||
        orb_write_file(NULL, 0, NULL, 0) != -1 || errno != EINVAL) return 10;
    {
        const int format_check = orb_test_format("c-sdk stdio: bounded integer and byte formatting");
        if (format_check) return format_check;
    }
    static const char print_ok[] = "c-sdk stdio: printf, puts, perror and stream output";
    if (stdio_print_probe() != 0 || orb_stdout_ascii(print_ok, sizeof print_ok - 1) != 0) return 115;
    if (orb_fd_write_available()) {
        const int write_check = orb_test_stream_write("/home/c-sdk-output.bin",
            "c-sdk stdio: sequential binary output and truncation");
        if (write_check != 0) return write_check;
        const int append_check = orb_test_stream_append("/home/c-sdk-append.bin",
            "c-sdk stdio: append creates and preserves exact cursor");
        if (append_check != 0) return append_check;
    }
    if (orb_fd_available()) {
        static const char stdio_path[] = "/home/c-sdk-stream.bin";
        const int stream_check = orb_test_stream_probe(stdio_path, sizeof stdio_path - 1,
            "c-sdk stdio: binary streams, EOF, errors and slot reuse");
        if (stream_check != 0) return stream_check;
        const int line_check = orb_test_stream_lines(stdio_path, sizeof stdio_path - 1,
            "c-sdk stdio: bounded lines, pushback and unchanged file");
        if (line_check != 0) return line_check;
        const int long_line = orb_test_stream_long_line(stdio_path, sizeof stdio_path - 1,
            "c-sdk stdio: 4 KiB line, binary tail and reopen");
        if (long_line != 0) return long_line;
        const int seek_check = orb_test_stream_seek(stdio_path,
            "c-sdk stdio: logical seek and tell with unchanged bytes");
        if (seek_check != 0) return seek_check;
        const int position_check = orb_test_stream_position(stdio_path,
            "c-sdk stdio: saved position, rewind and same-file stream");
        if (position_check != 0) return position_check;
        const int fd_check = check_descriptor_lifecycle();
        if (fd_check != 0) return fd_check;
        const int stat_check = stat_probe("/home/c-stat-proof.bin",
            "c-sdk stat: exact size, types and permission metadata");
        if (stat_check != 0) return stat_check;
        const int path_check = path_stdio_probe("/home/c-path-source.bin",
            "/home/c-path-destination.bin", "c-sdk stdio paths: rename and remove exact bytes");
        if (path_check != 0) return path_check;
    }
    static const char errno_ok[] = "c-sdk file errno: missing, short buffer and exact bytes";
    unsigned char *heap = calloc(23, 41);
    if (!heap || heap[942] != 0) return 31;
    heap[942] = 219;
    unsigned char *grown = realloc(heap, 4096);
    if (!grown || grown[942] != 219) return 32;
    free(grown);
    char *end;
    if (strtol("-0x2a!", &end, 0) != -42 || *end != '!') return 33;
    static const char heap_ok[] = "c-sdk heap: calloc realloc free strtol";
    if (orb_stdout_ascii(heap_ok, sizeof(heap_ok)-1) != 0) return 34;
    return orb_stdout_ascii(files_ok, sizeof files_ok - 1) == 0 &&
        orb_stdout_ascii(strings_ok, strlen(strings_ok)) == 0 &&
        orb_stdout_ascii(search_ok, sizeof search_ok - 1) == 0 &&
        orb_stdout_ascii(ctype_ok, sizeof ctype_ok - 1) == 0 &&
        orb_stdout_ascii(errno_ok, sizeof errno_ok - 1) == 0 ? 23 : 7;
}
