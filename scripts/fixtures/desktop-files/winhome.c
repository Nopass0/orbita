/* Freestanding Windows x64 console application. The input was written by
 * linhome. This program uses the Win32 file calls directly, without a CRT. */
#ifdef STACK_PROBE
#include "stack_probe.h"
#endif
typedef void *HANDLE;
typedef unsigned long DWORD;
typedef unsigned long long U64;
#define API __declspec(dllimport)
API HANDLE CreateFileA(const char *, DWORD, DWORD, void *, DWORD, DWORD, HANDLE);
API HANDLE CreateFileW(const unsigned short *, DWORD, DWORD, void *, DWORD, DWORD, HANDLE);
API int ReadFile(HANDLE, void *, DWORD, DWORD *, void *);
API int WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
API int GetFileSizeEx(HANDLE, U64 *);
API int CloseHandle(HANDLE);
API HANDLE GetStdHandle(DWORD);
API __declspec(noreturn) void ExitProcess(DWORD);

#ifdef TIMESTAMP_PROBE
API int GetFileInformationByHandle(HANDLE, DWORD *);
static U64 ticks(const DWORD *data) {
    return data[0] | ((U64)data[1] << 32);
}
#endif

#ifdef WIN_INFO_PROBE
#include "info_report.h"
API int GetFileInformationByHandleEx(HANDLE, DWORD, void *, DWORD);
typedef struct {
    U64 birth, access, write, change;
    DWORD attributes;
} BasicInfo;
typedef struct {
    U64 allocation, size;
    DWORD links;
    unsigned char deleted, directory;
} StandardInfo;
_Static_assert(sizeof(BasicInfo) == 40 && sizeof(StandardInfo) == 24, "Win64 ABI");
#endif

#if defined(WIN_TIME_PROBE) || defined(WIN_OFFSET_PROBE) || defined(WIN_PATH_PROBE)
API DWORD GetLastError(void);
#endif

#ifdef WIN_TIME_PROBE
API int GetFileTime(HANDLE, U64 *, U64 *, U64 *);
API int SetFileTime(HANDLE, const U64 *, const U64 *, const U64 *);

static DWORD check_saved_times(const char *bytes, DWORD n, char *report) {
    (void)report;
    /* Use two bytes of the fresh challenge. Both sides of the epoch are
     * checked through separate, metadata-only handles to the same file. */
    if (n != 22) return 70;
    U64 access = 116444735999999900ULL - (unsigned char)bytes[6];
    U64 write = 133644748341234500ULL + (unsigned char)bytes[n-1];
    HANDLE h = CreateFileW(L"winresult", 0x100, 7, 0, 3, 0x80, 0);
    if (h == (HANDLE)-1) return 71;
    if (!SetFileTime(h, 0, &access, &write)) return 72;
#ifdef WIN_INFO_PROBE
    BasicInfo basic;
    StandardInfo standard;
    if (GetFileInformationByHandleEx(h, 0, &basic, sizeof(basic)) ||
        GetLastError() != 5) return 90;
#endif
    if (!CloseHandle(h)) return 73;
#ifdef WIN_INFO_PROBE
    if (GetFileInformationByHandleEx(h, 1, &standard, sizeof(standard)) ||
        GetLastError() != 6) return 91;
#endif
    h = CreateFileW(L"winresult", 0x80, 7, 0, 3, 0x80, 0);
    if (h == (HANDLE)-1) return 74;
    U64 read_access, read_write;
    if (!GetFileTime(h, 0, &read_access, &read_write)) return 75;
    if (read_access != access || read_write != write) return 76;
#ifdef WIN_INFO_PROBE
    if (!GetFileInformationByHandleEx(h, 0, &basic, sizeof(basic))) return 92;
    if (basic.birth || basic.access != access || basic.write != write ||
        !basic.change || basic.attributes != 0x80) return 93;
    if (!GetFileInformationByHandleEx(h, 1, &standard, sizeof(standard))) return 94;
    if (standard.size != n + 8 || standard.allocation < standard.size ||
        standard.links != 1 || standard.deleted || standard.directory) return 95;
    info_report(report, standard.allocation, basic.change);
#endif
    return CloseHandle(h) ? 0 : 77;
}
#endif

#if defined(WIN_RESIZE_PROBE) || defined(WIN_OFFSET_PROBE)
API int SetFilePointerEx(HANDLE, long long, U64 *, DWORD);
#endif

#ifdef WIN_OFFSET_PROBE
API DWORD GetFileSize(HANDLE, DWORD *);
API DWORD SetFilePointer(HANDLE, long, long *, DWORD);

static DWORD check_offsets(HANDLE file, DWORD original, char expected) {
    DWORD high_size = 7, n;
    long high = 0;
    U64 position;
    char tail = 0;
    if (GetFileSize(file, &high_size) != original || high_size) return 131;
    /* The same DWORD indicates an error and then a successful 4 GiB - 1. */
    if (SetFilePointer(file, -1, 0, 0) != 0xffffffffUL || GetLastError() != 131) return 132;
    if (SetFilePointer(file, -1, &high, 0) != 0xffffffffUL || high || GetLastError()) return 133;
    if (SetFilePointer(file, 1, 0, 1) != 0xffffffffUL || GetLastError() != 87) return 134;
    if (SetFilePointer(file, 2, &high, 1) != 1 || high != 1) return 135;
    if (!SetFilePointerEx(file, 0, &position, 1) || position != 4294967297ULL) return 136;
    if (GetFileSize(file, 0) != original) return 137;
    if (SetFilePointer(file, -1, 0, 2) != original - 1) return 138;
    if (!ReadFile(file, &tail, 1, &n, 0) || n != 1 || tail != expected) return 139;
    if (SetFilePointer(file, 0, 0, 1) != original) return 140;
    return 0;
}
#endif

#ifdef WIN_RESIZE_PROBE
API int SetEndOfFile(HANDLE);

static DWORD check_resize(HANDLE file, U64 original) {
    U64 size;
    DWORD n;
    unsigned char fill[] = {1, 1};
    if (!SetFilePointerEx(file, 8193, 0, 0) || !SetEndOfFile(file)) return 80;
    if (!GetFileSizeEx(file, &size) || size != 8193) return 81;
    if (!SetFilePointerEx(file, 0, &size, 1) || size != 8193) return 82;
    if (!SetFilePointerEx(file, -2, 0, 2)) return 83;
    if (!ReadFile(file, fill, 2, &n, 0) || n != 2 || fill[0] || fill[1]) return 84;
    if (!SetFilePointerEx(file, original, 0, 0) || !SetEndOfFile(file)) return 85;
    if (!GetFileSizeEx(file, &size) || size != original) return 86;
    return 0;
}
#endif

static int write_bytes(HANDLE file, const char *data, DWORD length) {
    DWORD written;
    return WriteFile(file, data, length, &written, 0) && written == length;
}

#ifdef WIN_TREE_PROBE
#include "tree_probe.h"
#endif
#ifdef WIN_PATH_PROBE
#include "path_probe.h"
#endif
#ifdef WIN_ARGUMENT_PROBE
#include "arguments_probe.h"
#endif

static DWORD save(void) {
    static const char prefix[] = "windows:";
#ifdef WIN_INFO_PROBE
    static char message[] = INFO_FIELDS
#ifdef WIN_TREE_PROBE
        "windows verified tree cleanup\r\n"
#endif
        "windows verified FILETIME basic and standard"
#else
    static const char message[] =
#ifdef TIMESTAMP_PROBE
        "windows verified FILETIME"
#else
        "windows saved"
#endif
#endif
#ifdef WIN_PATH_PROBE
        " UTF-8 cwd"
#endif
#ifdef WIN_ARGUMENT_PROBE
        COMMAND_REPORT
#endif
#ifdef WIN_MODULE_PROBE
        " module A W"
#endif
#ifdef WIN_FIND_PROBE
        " find A 2"
#endif
#ifdef WIN_FIND_MIXED
        " cursor A W"
#endif
#ifdef WIN_OFFSET_PROBE
        " offsets 4294967297"
#endif
#ifdef WIN_RESIZE_PROBE
        " resized 8193 and restored"
#endif
        "\r\n";
    enum { capacity = 128 };
    DWORD n;
#ifdef STACK_PROBE
    Word group = stack_group();
    if (!probe(group)) return 31;
    char *bytes = (char *)(group - 12*GROUP - 1);
    U64 *size = (U64 *)(group - 14*GROUP);
#else
    char bytes[capacity];
    U64 value;
    U64 *size = &value;
#endif
    HANDLE file = CreateFileA("linresult", 0x80000000, 1, 0, 3, 0x80, 0);
    if (file == (HANDLE)-1) return 21;
#ifdef TIMESTAMP_PROBE
    /* BY_HANDLE_FILE_INFORMATION begins with attributes and three FILETIMEs.
     * Query before ReadFile can update the access time. */
    DWORD info[13];
    if (!GetFileInformationByHandle(file, info)) return 64;
    if (ticks(info + 3) != 116444735999999999ULL) return 65;
    if (ticks(info + 5) != 133644748341234567ULL) return 66;
#endif
#ifdef WIN_TIME_PROBE
    U64 birth = 1, access, write;
    if (!GetFileTime(file, &birth, &access, &write)) return 67;
    if (birth || access != ticks(info + 3) || write != ticks(info + 5)) return 68;
    /* The Linux source was deliberately opened without write access. */
    if (SetFileTime(file, 0, &write, &access) || GetLastError() != 5) return 69;
#endif
    if (!ReadFile(file, bytes, capacity, &n, 0) || n == 0 || n == capacity) return 22;
    if (!CloseHandle(file)) return 23;
    DWORD desired = 0x40000000;
#if defined(WIN_RESIZE_PROBE) || defined(WIN_OFFSET_PROBE)
    desired |= 0x80000000;
#endif
    file = CreateFileW(L"winresult", desired, 1, 0, 1, 0x80, 0);
    if (file == (HANDLE)-1) return 24;
    if (!write_bytes(file, prefix, sizeof(prefix)-1)) return 25;
    if (!write_bytes(file, bytes, n)) return 26;
    if (!GetFileSizeEx(file, size) || *size != n + sizeof(prefix)-1) return 27;
#ifdef WIN_OFFSET_PROBE
    DWORD checked = check_offsets(file, (DWORD)*size, bytes[n-1]);
    if (checked) return checked;
#endif
#ifdef WIN_RESIZE_PROBE
    DWORD resized = check_resize(file, *size);
    if (resized) return resized;
#endif
    if (!CloseHandle(file)) return 28;
#ifdef WIN_TIME_PROBE
#ifdef WIN_INFO_PROBE
    DWORD status = check_saved_times(bytes, n, message);
#else
    DWORD status = check_saved_times(bytes, n, 0);
#endif
    if (status) return status;
#endif
#ifdef WIN_TREE_PROBE
    DWORD tree = check_tree(bytes, n);
    if (tree) return tree;
#endif
#ifdef WIN_PATH_PROBE
    DWORD paths = check_paths(bytes, n);
    if (paths) return paths;
#endif
#ifdef WIN_ARGUMENT_PROBE
    DWORD arguments = check_arguments(bytes, n);
    if (arguments) return arguments;
#endif
    return write_bytes(GetStdHandle(-11), message, sizeof(message)-1) ? 0 : 29;
}

void mainCRTStartup(void) {
    ExitProcess(save());
}
