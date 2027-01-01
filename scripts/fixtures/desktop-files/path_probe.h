/* Windows x64 path marshalling with a live OrbitaFS current directory.
 * A and W must agree on one object. The caller has no CRT or path shim. */
#ifndef WIN_TREE_PROBE
API int CreateDirectoryA(const char *, void *);
#endif
API int SetCurrentDirectoryA(const char *);
API int SetCurrentDirectoryW(const unsigned short *);
API DWORD GetCurrentDirectoryA(DWORD, char *);
API DWORD GetCurrentDirectoryW(DWORD, unsigned short *);
API DWORD GetFullPathNameA(const char *, DWORD, char *, char **);
API DWORD GetFullPathNameW(const unsigned short *, DWORD, unsigned short *, unsigned short **);

static int equal_bytes(const void *left, const void *right, DWORD bytes) {
    const unsigned char *a = left, *b = right;
    for (DWORD i = 0; i < bytes; ++i)
        if (a[i] != b[i]) return 0;
    return 1;
}

#ifdef WIN_MODULE_PROBE
API DWORD GetModuleFileNameA(HANDLE, char *, DWORD);
API DWORD GetModuleFileNameW(HANDLE, unsigned short *, DWORD);

/* The image is still rooted at C: after changing into a subdirectory.
 * Short outputs include the NUL and leave the next code unit alone. */
static DWORD check_module(int changed) {
    static const char name[] = "C:\\winhome.exe";
    static const unsigned short wide[] = L"C:\\winhome.exe";
    char a[sizeof(name)];
    unsigned short w[sizeof(wide)/2];
    if (GetModuleFileNameA(0, a, sizeof(a)) != sizeof(a)-1 ||
        !equal_bytes(a, name, sizeof(name))) return 161;
    if (GetModuleFileNameW(0, w, sizeof(w)/2) != sizeof(w)/2-1 ||
        !equal_bytes(w, wide, sizeof(wide))) return 162;
    if (!changed) return 0;
    if (GetModuleFileNameA(0, a, 4) != 4 || GetLastError() != 122 ||
        !equal_bytes(a, "C:\\", 4) || a[4] != name[4]) return 163;
    if (GetModuleFileNameW(0, w, 4) != 4 || GetLastError() != 122 ||
        !equal_bytes(w, L"C:\\", 8) || w[4] != wide[4]) return 164;
    return 0;
}
#endif

#ifdef WIN_FIND_PROBE
#include "find_probe.h"
#endif

static DWORD check_paths(const char *input, DWORD length) {
    static const char cwd[] = "C:\\тест";
    static const char path[] = "C:\\тест\\файл.txt";
    static const unsigned short dir[] = L"C:\\тест";
    static const unsigned short full[] = L"C:\\тест\\файл.txt";
    static const unsigned short slash[] = L"C:\\тест\\";
    enum { count = sizeof(full)/2, units = sizeof(dir)/2 };
    _Static_assert(sizeof(cwd) == 12 && units == 8, "UTF-8 and UTF-16LE");
    char a[sizeof(path)], *leaf = a;
    unsigned short w[count], *part = w;
#ifdef WIN_MODULE_PROBE
    DWORD module = check_module(0);
    if (module) return module;
#endif
    if (length != 22 || !CreateDirectoryA("тест", 0) ||
        !SetCurrentDirectoryA("тест")) return 141;
    if (GetCurrentDirectoryA(0, 0) != sizeof(cwd) ||
        GetCurrentDirectoryA(sizeof(cwd), a) != sizeof(cwd)-1 ||
        !equal_bytes(a, cwd, sizeof(cwd))) return 142;
    if (SetCurrentDirectoryA("missing") || GetLastError() != 2) return 143;
    if (GetCurrentDirectoryW(units, w) != units-1 ||
        !equal_bytes(w, dir, sizeof(dir))) return 144;

#ifdef WIN_MODULE_PROBE
    module = check_module(1);
    if (module) return module;
#endif

    /* A short buffer leaves both the caller's data and file pointer alone. */
    if (GetFullPathNameA("файл.txt", sizeof(a)-1, a, &leaf) != sizeof(a) ||
        leaf != a || !equal_bytes(a, cwd, sizeof(cwd))) return 145;
    if (GetFullPathNameA("файл.txt", sizeof(a), a, &leaf) != sizeof(a)-1 ||
        leaf != a + sizeof(cwd) || !equal_bytes(a, path, sizeof(path))) return 146;
    if (GetFullPathNameW(L"файл.txt", count, w, &part) != count-1 ||
        part != w + units || !equal_bytes(w, full, sizeof(full))) return 147;
    if (GetFullPathNameW(L".\\", count, w, &part) != units ||
        part || !equal_bytes(w, slash, sizeof(slash))) return 148;

    HANDLE file = CreateFileA(a, 0x40000000, 0, 0, 1, 0x80, 0);
    if (file == (HANDLE)-1 || !write_bytes(file, input+6, 16) || !CloseHandle(file)) return 149;
    file = CreateFileW(L"файл.txt", 0x80000000, 0, 0, 3, 0x80, 0);
    char saved[17];
    DWORD n;
    if (file == (HANDLE)-1 || !ReadFile(file, saved, sizeof(saved), &n, 0) ||
        n != 16 || !equal_bytes(input+6, saved, 16) || !CloseHandle(file)) return 150;
#ifdef WIN_FIND_PROBE
    DWORD found = check_utf8_search(input+6);
    if (found) return found;
#endif
    if (!SetCurrentDirectoryW(L"..") || GetCurrentDirectoryA(sizeof(a), a) != 3 ||
        !equal_bytes(a, "C:\\", 4)) return 151;
    return 0;
}
