/* Standalone PE32+ console probe. The shell chooses both file names and
 * contents after this binary is linked. No CRT, argv, stdin or helper DLL. */
#ifdef STACK_PROBE
#include "stack_probe.h"
#endif
typedef void *HANDLE;
typedef unsigned long DWORD;
typedef unsigned short WCHAR;
typedef struct {
    DWORD attributes, times[6], high, low, reserved[2];
    WCHAR name[260], alternate[14];
} Entry;
_Static_assert(sizeof(Entry) == 592, "WIN32_FIND_DATAW");
#define API __declspec(dllimport)
#define BAD ((HANDLE)-1)
API HANDLE FindFirstFileW(const WCHAR *, Entry *);
API HANDLE FindFirstFileExW(const WCHAR *, DWORD, Entry *, DWORD, void *, DWORD);
API int FindNextFileW(HANDLE, Entry *);
API int FindClose(HANDLE);
API DWORD GetLastError(void);
API HANDLE CreateFileW(const WCHAR *, DWORD, DWORD, void *, DWORD, DWORD, HANDLE);
API int ReadFile(HANDLE, void *, DWORD, DWORD *, void *);
API int WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
API int CloseHandle(HANDLE);
API HANDLE GetStdHandle(DWORD);
API __declspec(noreturn) void ExitProcess(DWORD);

#ifdef MOVE_PROBE
API int MoveFileA(const char *, const char *);
API int MoveFileW(const WCHAR *, const WCHAR *);
API int MoveFileExA(const char *, const char *, DWORD);
API int MoveFileExW(const WCHAR *, const WCHAR *, DWORD);

static int absent(const WCHAR *name) {
    return CreateFileW(name, 0x80000000, 7, 0, 3, 0x80, 0) == BAD
        && GetLastError() == 2;
}

static int publish(void) {
    if (!MoveFileA("winresult", "winpart")
        || !MoveFileW(L"winpart", L"winready")
        || !MoveFileExA("winready", "winpart", 0)) return 0;
    /* A still-open version denies replacement. After it closes a plain
     * move must also fail. Only REPLACE_EXISTING may publish our bytes. */
    HANDLE marker = CreateFileW(L"winresult", 0x40000000, 1, 0, 1, 0x80, 0);
    return marker != BAD && !MoveFileExW(L"winpart", L"winresult", 1)
        && GetLastError() == 32 && CloseHandle(marker)
        && !MoveFileW(L"winpart", L"winresult") && GetLastError() == 183
        && MoveFileExW(L"winpart", L"winresult", 1)
        && absent(L"winpart") && absent(L"winready");
}
#endif

static int write_bytes(HANDLE file, const char *data, DWORD length) {
    DWORD written;
    return WriteFile(file, data, length, &written, 0) && written == length;
}

static DWORD save(void) {
    static const char prefix[] = "windows:";
    static const char message[] = "windows saved\r\n";
#ifdef STACK_PROBE
    Word group = stack_group();
    if (!probe(group)) return 31;
    // First kernel write through FindFirstFileW, then ReadFile spans
    // two more groups even when the first match is the shorter file.
    // Keep the normal fixture's lvalue, including its address for API calls.
#define entry (*(Entry *)(group - 14*GROUP))
    char (*data)[64] = (char (*)[64])(group - 12*GROUP - 8);
#else
    Entry entry;
    char data[2][64];
#endif
    DWORD lengths[2], seen = 0;
    HANDLE scan = FindFirstFileW(L"orb*.pc", &entry);
    if (scan == BAD) return 41;
    do {
        /* Classify by prefix, without assuming a filesystem sort order. */
        DWORD slot = entry.name[3] == 'a' ? 0 : 1;
        if ((slot && entry.name[3] != 'z') || (seen & (1u << slot))
            || (entry.attributes & 0x10) || entry.high || !entry.low
            || entry.low > sizeof(data[slot]) || entry.alternate[0]) return 42;
        HANDLE src = CreateFileW(entry.name, 0x80000000, 7, 0, 3, 0x80, 0);
        if (src == BAD) return 43;
        if (!ReadFile(src, data[slot], sizeof(data[slot]), &lengths[slot], 0)
            || lengths[slot] != entry.low || !CloseHandle(src)) return 44;
        seen |= 1u << slot;
    } while (FindNextFileW(scan, &entry));
    if (GetLastError() != 18 || !FindClose(scan) || seen != 3) return 45;

    /* Repeat using a differently cased mask, basic info and a large-fetch
     * hint. There is exactly one second input file. */
    scan = FindFirstFileExW(L"ORBZ*.PC", 1, &entry, 0, 0, 2);
    if (scan == BAD || entry.low != lengths[1] || FindNextFileW(scan, &entry)
        || GetLastError() != 18 || !FindClose(scan)) return 46;
#undef entry
    HANDLE dst = CreateFileW(L"winresult", 0x40000000, 1, 0, 1, 0x80, 0);
    if (dst == BAD) return 47;
    if (!write_bytes(dst, prefix, sizeof(prefix)-1)
        || !write_bytes(dst, data[0], lengths[0])
        || !write_bytes(dst, data[1], lengths[1]) || !CloseHandle(dst)) return 48;
#ifdef MOVE_PROBE
    if (!publish()) return 50;
#endif
    return write_bytes(GetStdHandle(-11), message, sizeof(message)-1) ? 0 : 49;
}

void mainCRTStartup(void) {
    ExitProcess(save());
}
