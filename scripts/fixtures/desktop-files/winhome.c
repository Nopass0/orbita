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

static int write_bytes(HANDLE file, const char *data, DWORD length) {
    DWORD written;
    return WriteFile(file, data, length, &written, 0) && written == length;
}

static DWORD save(void) {
    static const char prefix[] = "windows:";
#ifdef TIMESTAMP_PROBE
    static const char message[] = "windows verified FILETIME\r\n";
#else
    static const char message[] = "windows saved\r\n";
#endif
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
    if (!ReadFile(file, bytes, capacity, &n, 0) || n == 0 || n == capacity) return 22;
    if (!CloseHandle(file)) return 23;
    file = CreateFileW(L"winresult", 0x40000000, 1, 0, 1, 0x80, 0);
    if (file == (HANDLE)-1) return 24;
    if (!write_bytes(file, prefix, sizeof(prefix)-1)) return 25;
    if (!write_bytes(file, bytes, n)) return 26;
    if (!GetFileSizeEx(file, size) || *size != n + sizeof(prefix)-1) return 27;
    if (!CloseHandle(file)) return 28;
    return write_bytes(GetStdHandle(-11), message, sizeof(message)-1) ? 0 : 29;
}

void mainCRTStartup(void) {
    ExitProcess(save());
}
