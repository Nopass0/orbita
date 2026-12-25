#include "orbita.h"
#include <string.h>
#include <ctype.h>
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
#include "../cxx-stl-probe.h"
#include "../math-transcendental-probe.h"
#include "../math-long-double-probe.h"
#include "../scanf-probe.h"
#include "../wchar-io-probe.h"
#include "../wchar-format-probe.h"
#include "../setjmp-probe.h"
#include "../strtod-probe.h"
#include "../stat-probe.h"
#include "../path-stdio-probe.h"
#include "../atomic-probe.h"
#include "../uchar-probe.h"

/* A freestanding template and constructor; no hosted headers or runtime. */
template <typename T> class Counter {
    T value_;
public:
    constexpr explicit Counter(T initial) : value_(initial) {}
    constexpr T add(T increment) { return value_ += increment; }
};

static_assert(Counter<int>(4).add(5) == 9, "constexpr template");

// C and C++ follow one another in the combined test image only.
static int check_descriptor_isolation(const char *path, size_t path_len, unsigned char expected) {
    constexpr char token_path[] = "/home/fd-c-token.bin";
    constexpr char isolated[] = "cpp-sdk fd: prior process token rejected and slots reclaimed";
    constexpr char fresh[] = "cpp-sdk fd: fresh chunk and EOF";
    int64_t stale = 0;
    const auto shared = orb_fs_read_into(token_path, sizeof token_path - 1, &stale, sizeof stale);
    unsigned char tmp = 0;
    if (shared != -ORB_FS_NOT_FOUND && shared != static_cast<int64_t>(sizeof stale)) return 7;
    if (shared == static_cast<int64_t>(sizeof stale) && (stale <= 0 ||
        orb_fd_read(static_cast<uint64_t>(stale), &tmp, 1) != -ORB_FS_BAD_DESCRIPTOR)) return 8;
    const auto fd = orb_fd_open_read(path, path_len);
    if (fd <= 0 || fd == stale || orb_fd_read(static_cast<uint64_t>(fd), &tmp, 1) != 1 ||
        tmp != expected || orb_fd_read(static_cast<uint64_t>(fd), &tmp, 1) != 0) return 9;
    for (int i = 1; i < 16; ++i) {
        if (orb_fd_open_read(path, path_len) <= 0) return 10;
    }
    if (orb_fd_open_read(path, path_len) != -ORB_FS_DESCRIPTOR_LIMIT ||
        orb_fd_close(static_cast<uint64_t>(fd)) != 0 ||
        orb_stdout_ascii(fresh, sizeof fresh - 1) != 0) return 11;
    if (shared == static_cast<int64_t>(sizeof stale) && orb_stdout_ascii(isolated, sizeof isolated - 1) != 0) return 12;
    return 0;
}

extern "C" int orb_app_main(void) {
    static const char integer_ok[] = "cpp-sdk stdlib: C locale base detection, limits and end pointers";
    char *integer_end = 0;
    errno = EDOM;
    if (strtol(" -0x2a!", &integer_end, 0) != -42 || *integer_end != '!' || errno != EDOM ||
        strtoul("-1", &integer_end, 10) != ULONG_MAX || *integer_end != 0 || errno != EDOM ||
        strtoll("-9223372036854775808!", &integer_end, 10) != LLONG_MIN ||
        *integer_end != '!' || errno != EDOM ||
        strtoull("18446744073709551616001?", &integer_end, 10) != ULLONG_MAX ||
        *integer_end != '?' || errno != ERANGE ||
        orb_stdout_ascii(integer_ok, sizeof integer_ok - 1) != 0) return 19;

    static const char mbascii_ok[] = "cpp-sdk stdlib: fixed-C-locale wide conversion";
    if (!mbascii_probe() || orb_stdout_ascii(mbascii_ok, sizeof mbascii_ok - 1) != 0) return 72;
    static const char restartable_ok[] = "cpp-sdk wchar: restartable ASCII conversion";
    if (!restartable_probe() || orb_stdout_ascii(restartable_ok, sizeof restartable_ok - 1) != 0) return 83;
    static const char restartable_strings_ok[] = "cpp-sdk wchar: restartable ASCII strings";
    if (!restartable_strings_probe() || orb_stdout_ascii(restartable_strings_ok, sizeof restartable_strings_ok - 1) != 0) return 84;
    static const char wchar_ok[] = "cpp-sdk wchar: ASCII byte, wide strings and bounded searches";
    if (!wchar_probe() || orb_stdout_ascii(wchar_ok, sizeof wchar_ok - 1) != 0) return 73;
    static const char wide_collation_ok[] = "cpp-sdk wchar: fixed C collation and exact wide keys";
    if (!wchar_collation_probe() || orb_stdout_ascii(wide_collation_ok, sizeof wide_collation_ok - 1) != 0) return 85;
    static const char wide_tokens_ok[] = "cpp-sdk wchar: interleaved token cursors and variable separators";
    if (!wchar_token_probe() || orb_stdout_ascii(wide_tokens_ok, sizeof wide_tokens_ok - 1) != 0) return 86;
    static const char wchar_write_ok[] = "cpp-sdk wchar: guarded copy, concat and overlap";
    if (!wchar_write_probe() || orb_stdout_ascii(wchar_write_ok, sizeof wchar_write_ok - 1) != 0) return 74;
    static const char wctype_ok[] = "cpp-sdk wctype: fixed ASCII classes and case mapping";
    if (!wctype_probe() || orb_stdout_ascii(wctype_ok, sizeof wctype_ok - 1) != 0) return 75;
    static const char wctype_descriptor_ok[] = "cpp-sdk wctype: named ASCII descriptors";
    if (!wctype_descriptor_probe() || orb_stdout_ascii(wctype_descriptor_ok,
            sizeof wctype_descriptor_ok - 1) != 0) return 76;
    static const char locale_ok[] = "cpp-sdk locale: fixed C categories and formatting conventions";
    if (!test_c_locale() || orb_stdout_ascii(locale_ok, sizeof locale_ok - 1) != 0) return 77;
    static const char wide_integer_ok[] = "cpp-sdk wchar: integer bases, boundaries and end pointers";
    if (!wide_integer_probe() || orb_stdout_ascii(wide_integer_ok, sizeof wide_integer_ok - 1) != 0) return 78;
    static const char atoi_ok[] = "cpp-sdk stdlib: shorthand decimal conversions";
    if (!decimal_ato_probe() || orb_stdout_ascii(atoi_ok, sizeof atoi_ok - 1) != 0) return 71;

    static const char copy_ok[] = "cpp-sdk string: copy, padding and bounded concatenation";
    errno = EDOM;
    if (!orb_test_copy_concat() || errno != EDOM ||
        orb_stdout_ascii(copy_ok, sizeof copy_ok - 1) != 0) return 20;

    static const char collation_ok[] = "cpp-sdk string: C locale collation and length-only transform";
    errno = EDOM;
    if (!c_locale_collation_probe() || errno != EDOM ||
        orb_stdout_ascii(collation_ok, sizeof collation_ok - 1) != 0) return 21;

    static const char tokenize_ok[] = "cpp-sdk string: in-place tokenization and sequence reset";
    if (!c_tokenize_probe() || errno != EDOM ||
        orb_stdout_ascii(tokenize_ok, sizeof tokenize_ok - 1) != 0) return 24;
    static const char case_ok[] = "cpp-sdk strings: case comparison in the C locale";
    if (!c_byte_case_probe() || errno != EDOM ||
        orb_stdout_ascii(case_ok, sizeof case_ok - 1) != 0) return 94;
    static const char copy_end_ok[] = "cpp-sdk string: copy returns exact destination end";
    if (!c_byte_copy_end_probe() || errno != EDOM ||
        orb_stdout_ascii(copy_end_ok, sizeof copy_end_ok - 1) != 0) return 95;
    static const char length_ok[] = "cpp-sdk string: bounded byte length";
    const char bytes[] = {'a', (char)0xe9, 'b'};
    const char stopped[] = {'a', 0, 'b'};
    if (strnlen(bytes, 0) != 0 || strnlen(bytes, sizeof bytes) != sizeof bytes ||
        strnlen(stopped, 1) != 1 || strnlen(stopped, sizeof stopped) != 1 ||
        errno != EDOM || orb_stdout_ascii(length_ok, sizeof length_ok - 1) != 0) return 93;
    static const char reentrant_ok[] = "cpp-sdk string: independent byte token cursors";
    if (!c_reentrant_tokenize_probe() || errno != EDOM ||
        orb_stdout_ascii(reentrant_ok, sizeof reentrant_ok - 1) != 0) return 92;
    static const char fields_ok[] = "cpp-sdk string: split preserves empty fields";
    if (!c_empty_fields_probe() || errno != EDOM ||
        orb_stdout_ascii(fields_ok, sizeof fields_ok - 1) != 0) return 94;

    static const char bounded_copy_ok[] = "cpp-sdk string: size-bounded copy and append";
    if (!c_bounded_copy_probe() || errno != EDOM ||
        orb_stdout_ascii(bounded_copy_ok, sizeof bounded_copy_ok - 1) != 0) return 95;
    static const char byte_search_ok[] = "cpp-sdk string: reverse bytes and terminator fallback";
    if (!c_byte_search_probe() || errno != EDOM ||
        orb_stdout_ascii(byte_search_ok, sizeof byte_search_ok - 1) != 0) return 96;

    static const char sequence_ok[] = "cpp-sdk string: bounded binary and ASCII subsequences";
    if (!c_sequence_search_probe() || errno != EDOM ||
        orb_stdout_ascii(sequence_ok, sizeof sequence_ok - 1) != 0) return 97;

    static const char heap_requests_ok[] = "cpp-sdk heap: checked arrays and aligned output";
    if (!c_heap_requests_probe() ||
        orb_stdout_ascii(heap_requests_ok, sizeof heap_requests_ok - 1) != 0) return 112;

    static const char rand_ok[] = "cpp-sdk stdlib: seeded deterministic rand and default reset";
    errno = EDOM;
    if (!rand_probe() || errno != EDOM ||
        orb_stdout_ascii(rand_ok, sizeof rand_ok - 1) != 0) return 87;

    static const char entropy_ready[] = "cpp-sdk entropy: guarded getrandom and getentropy passed";
    static const char entropy_missing[] = "cpp-sdk entropy: kernel source unavailable";
    const int entropy = entropy_probe();
    if (entropy < 0 || (entropy ? orb_stdout_ascii(entropy_ready, sizeof entropy_ready - 1)
                               : orb_stdout_ascii(entropy_missing, sizeof entropy_missing - 1))) return 87;

    static const char delimiter_ok[] = "cpp-sdk string: bounded delimiter copy and untouched tail";
    errno = EDOM;
    if (!orb_memccpy_probe() || errno != EDOM ||
        orb_stdout_ascii(delimiter_ok, sizeof delimiter_ok - 1) != 0) return 90;

    static const char wipe_ok[] = "cpp-sdk string: explicit fill preserved";
    errno = EDOM;
    if (!orb_memset_explicit_probe() || errno != EDOM ||
        orb_stdout_ascii(wipe_ok, sizeof wipe_ok - 1) != 0) return 91;

    static const char owned_ok[] = "cpp-sdk string: owned duplication, ENOMEM and heap recovery";
    if (!c_string_alloc_probe() || orb_stdout_ascii(owned_ok, sizeof owned_ok - 1) != 0) return 89;

    static const char monotonic_ok[] = "cpp-sdk time: monotonic milliseconds advanced";
    if (!time_monotonic_probe() ||
        orb_stdout_ascii(monotonic_ok, sizeof monotonic_ok - 1) != 0) return 132;
    static const char utc_ok[] = "cpp-sdk time: UTC calendar and wide difference";
    if (!utc_probe() || orb_stdout_ascii(utc_ok, sizeof utc_ok - 1) != 0) return 88;
    static const char local_calendar_ok[] = "cpp-sdk time: local calendar, mktime and ctime";
    if (!local_calendar_probe() || orb_stdout_ascii(local_calendar_ok, sizeof local_calendar_ok - 1) != 0) return 114;
    constexpr char realtime_ok[] = "cpp-sdk time: RTC epoch seconds, C11 UTC and CLOCK_REALTIME";
    if (!realtime_probe() || orb_stdout_ascii(realtime_ok, sizeof realtime_ok - 1) != 0) return 146;
    static const char clock_resolution_ok[] = "cpp-sdk time: clock_getres verified";
    if (!clock_resolution_probe() ||
        orb_stdout_ascii(clock_resolution_ok, sizeof clock_resolution_ok - 1) != 0) return 151;
    static const char timespec_resolution_ok[] = "cpp-sdk time: timespec_getres verified";
    if (!wall_resolution_probe() ||
        orb_stdout_ascii(timespec_resolution_ok, sizeof timespec_resolution_ok - 1) != 0) return 153;
    static const char calendar_text_ok[] = "cpp-sdk time: bounded calendar text";
    if (!calendar_text_probe() || orb_stdout_ascii(calendar_text_ok, sizeof calendar_text_ok - 1) != 0) return 93;
    static const char calendar_format_ok[] = "cpp-sdk time: bounded strftime subset";
    if (!calendar_format_probe() || orb_stdout_ascii(calendar_format_ok, sizeof calendar_format_ok - 1) != 0) return 94;
    static const char calendar_week_ok[] = "cpp-sdk time: calendar week boundaries";
    if (!calendar_week_probe() || orb_stdout_ascii(calendar_week_ok, sizeof calendar_week_ok - 1) != 0) return 111;
    static const char calendar_c_locale_ok[] = "cpp-sdk time: fixed C locale formats";
    if (!calendar_c_locale_probe() || orb_stdout_ascii(calendar_c_locale_ok, sizeof calendar_c_locale_ok - 1) != 0) return 113;

    static const char arithmetic_ok[] = "cpp-sdk stdlib: signed integer magnitude and quotient/remainder";
    errno = EDOM;
    if (!int_arithmetic_probe() || errno != EDOM ||
        orb_stdout_ascii(arithmetic_ok, sizeof arithmetic_ok - 1) != 0) return 17;
    static const char math_ok[] = "cpp-sdk math: rounding, remainder, root and classes";
    if (!fenv_probe() || math_probe() != 0 || orb_stdout_ascii(math_ok, sizeof math_ok - 1) != 0) return 116;
    static const char math_extra_ok[] = "cpp-sdk math: decomposition, gamma, error function and fused operations";
    if (math_extra_probe() != 0
        || orb_stdout_ascii(math_extra_ok, sizeof math_extra_ok - 1) != 0) return 153;
    static const char assert_mode_ok[] = "cpp-sdk assert: repeated inclusion and NDEBUG";
    if (!assert_mode_probe()
        || orb_stdout_ascii(assert_mode_ok, sizeof assert_mode_ok - 1) != 0) return 232;
    static const char posix_fs_ok[] = "cpp-sdk posix: symlink, readlink, truncate, fsync and at paths";
    const int posix_fs_status = posix_fs_probe();
    if (posix_fs_status != 0) return 160 + posix_fs_status;
    if (orb_fd_available() && orb_stdout_ascii(posix_fs_ok, sizeof posix_fs_ok - 1) != 0) return 155;
    static const char cxx_stl_ok[] = "cpp-sdk stl: vector, string, array, algorithms, memory and traits";
    if (cxx_stl_probe(orb_fd_available() != 0) != 0
        || orb_stdout_ascii(cxx_stl_ok, sizeof cxx_stl_ok - 1) != 0) return 154;
    static const char math_transcendental_ok[] = "cpp-sdk math transcendental: exp, log, pow and trig";
    if (!math_transcendental_probe()
        || orb_stdout_ascii(math_transcendental_ok, sizeof math_transcendental_ok - 1) != 0) return 126;
    static const char math_long_double_ok[] = "cpp-sdk math long double: x87 extended rounding and functions";
    if (!math_long_double_probe()
        || orb_stdout_ascii(math_long_double_ok, sizeof math_long_double_ok - 1) != 0) return 127;
    static const char scanf_ok[] = "cpp-sdk scanf: integers, scansets, %n and file stream";
    if (scanf_probe() != 0 || orb_stdout_ascii(scanf_ok, sizeof scanf_ok - 1) != 0) return 121;
    static const char wchar_io_ok[] = "cpp-sdk wchar io: byte streams, pushback and EOF";
    if (!wchar_io_probe() || orb_stdout_ascii(wchar_io_ok, sizeof wchar_io_ok - 1) != 0) return 122;
    static const char wprintf_ok[] = "cpp-sdk wprintf: wide formatting and stream output";
    if (!wchar_format_probe() || orb_stdout_ascii(wprintf_ok, sizeof wprintf_ok - 1) != 0) return 123;
    static const char setjmp_ok[] = "cpp-sdk setjmp/signal: non-local jumps and synchronous handlers";
    if (!setjmp_probe() || orb_stdout_ascii(setjmp_ok, sizeof setjmp_ok - 1) != 0) return 124;
    static const char strtod_ok[] = "cpp-sdk strtod: decimal, hex, end pointer and range";
    if (!strtod_probe() || orb_stdout_ascii(strtod_ok, sizeof strtod_ok - 1) != 0) return 125;
    static const char atomics_ok[] = "cpp-sdk atomics: load, exchange, CAS, fetch and flag";
    if (!atomic_probe() || orb_stdout_ascii(atomics_ok, sizeof atomics_ok - 1) != 0) return 130;
    static const char uchar_ok[] = "cpp-sdk uchar: UTF-16 and UTF-32 ASCII conversions";
    if (!uchar_probe() || orb_stdout_ascii(uchar_ok, sizeof uchar_ok - 1) != 0) return 131;

    static const char intmax_ok[] = "cpp-sdk inttypes: greatest-width conversion and arithmetic";
    if (!intmax_probe() || orb_stdout_ascii(intmax_ok, sizeof intmax_ok - 1) != 0) return 22;

    static const char sort_ok[] = "cpp-sdk stdlib: generic sort and binary search";
    if (!sort_probe() || orb_stdout_ascii(sort_ok, sizeof sort_ok - 1) != 0) return 18;

    const volatile int guest_input = 7;
    Counter<int> count(5);
    const unsigned char byte = static_cast<unsigned char>(count.add(guest_input));
    unsigned char read_back = 0;
    constexpr char path[] = "/home/cpp-sdk-roundtrip.bin";
    constexpr char ok[] = "cpp-sdk smoke: template and binary file";
    if (byte != 12 || orb_fs_write(path, sizeof path - 1, &byte, 1) != ORB_FS_OK ||
        orb_fs_read_into(path, sizeof path - 1, &read_back, 1) != 1 || read_back != byte) {
        return 1;
    }
    constexpr char string_ok[] = "cpp-sdk string smoke: C linkage";
    unsigned char other = 0;
    if (memcpy(&other, &byte, 1) != &other || memcmp(&other, &read_back, 1) != 0) {
        return 2;
    }
    char label[] = "cpp-sdk";
    const char *fixed = label;
    char *hit = strchr(label, 'p');
    const char *last = strrchr(fixed, 'p');
    void *data = memchr(label, '-', sizeof label);
    const void *read_only = memchr(fixed, 'k', sizeof label);
    if (hit != label + 1 || last != fixed + 2 || data != label + 3 ||
        read_only != fixed + 6 || strcmp(fixed, "cpp-sdk") != 0 ||
        strstr(fixed, "sdk") != fixed + 4 || strpbrk(fixed, "z-") != fixed + 3) return 4;
    constexpr char search_ok[] = "cpp-sdk libc search: mutable and const overloads";
    const volatile int letter = 'F', high_byte = 0xfe;
    if (!isxdigit(letter) || !isupper(letter) || tolower(letter) != 'f' ||
        !islower(tolower(letter)) || !isblank('\t') || isblank('\n') ||
        !isspace('\n') || !iscntrl(0x7f) || isprint(0x7f) ||
        !isgraph('!') || !ispunct('!') || !isalnum('0') || !isdigit('0') ||
        isalpha(high_byte) || toupper(high_byte) != high_byte || tolower(-1) != -1) return 5;
    constexpr char ctype_ok[] = "cpp-sdk ctype: C locale bytes and case";
    constexpr char errno_path[] = "/home/cpp-errno.bin";
    constexpr char errno_missing[] = "/home/cpp-errno-missing";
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
        orb_write_file(NULL, 0, NULL, 0) != -1 || errno != EINVAL) return 6;
    {
        const int format_check = orb_test_format("cpp-sdk stdio: bounded integer and byte formatting");
        if (format_check) return format_check;
    }
    if (orb_fd_write_available()) {
        const int write_check = orb_test_stream_write("/home/cpp-sdk-output.bin",
            "cpp-sdk stdio: sequential binary output and truncation");
        if (write_check != 0) return write_check;
        const int append_check = orb_test_stream_append("/home/cpp-sdk-append.bin",
            "cpp-sdk stdio: append creates and preserves exact cursor");
        if (append_check != 0) return append_check;
    }
    if (orb_fd_available()) {
        static const char stdio_path[] = "/home/cpp-sdk-stream.bin";
        const int stream_check = orb_test_stream_probe(stdio_path, sizeof stdio_path - 1,
            "cpp-sdk stdio: binary streams, EOF, errors and slot reuse");
        if (stream_check != 0) return stream_check;
        const int line_check = orb_test_stream_lines(stdio_path, sizeof stdio_path - 1,
            "cpp-sdk stdio: bounded lines, pushback and unchanged file");
        if (line_check != 0) return line_check;
        const int long_line = orb_test_stream_long_line(stdio_path, sizeof stdio_path - 1,
            "cpp-sdk stdio: 4 KiB line, binary tail and reopen");
        if (long_line != 0) return long_line;
        const int seek_check = orb_test_stream_seek(stdio_path,
            "cpp-sdk stdio: logical seek and tell with unchanged bytes");
        if (seek_check != 0) return seek_check;
        const int position_check = orb_test_stream_position(stdio_path,
            "cpp-sdk stdio: saved position, rewind and same-file stream");
        if (position_check != 0) return position_check;
        const int fd_check = check_descriptor_isolation(path, sizeof path - 1, byte);
        if (fd_check != 0) return fd_check;
        const int stat_check = stat_probe("/home/cpp-stat-proof.bin",
            "cpp-sdk stat: exact size, types and permission metadata");
        if (stat_check != 0) return stat_check;
        const int path_check = path_stdio_probe("/home/cpp-path-source.bin",
            "/home/cpp-path-destination.bin", "cpp-sdk stdio paths: rename and remove exact bytes");
        if (path_check != 0) return path_check;
    }
    constexpr char errno_ok[] = "cpp-sdk file errno: missing, short buffer and exact bytes";
    return orb_stdout_ascii(ok, sizeof ok - 1) == 0 &&
        orb_stdout_ascii(string_ok, strlen(string_ok)) == 0 &&
        orb_stdout_ascii(search_ok, sizeof search_ok - 1) == 0 &&
        orb_stdout_ascii(ctype_ok, sizeof ctype_ok - 1) == 0 &&
        orb_stdout_ascii(errno_ok, sizeof errno_ok - 1) == 0 ? 27 : 3;
}
