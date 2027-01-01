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
    if (length != 22 || !CreateDirectoryA("тест", 0) ||
        !SetCurrentDirectoryA("тест")) return 141;
    if (GetCurrentDirectoryA(0, 0) != sizeof(cwd) ||
        GetCurrentDirectoryA(sizeof(cwd), a) != sizeof(cwd)-1 ||
        !equal_bytes(a, cwd, sizeof(cwd))) return 142;
    if (SetCurrentDirectoryA("missing") || GetLastError() != 2) return 143;
    if (GetCurrentDirectoryW(units, w) != units-1 ||
        !equal_bytes(w, dir, sizeof(dir))) return 144;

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
    if (!SetCurrentDirectoryW(L"..") || GetCurrentDirectoryA(sizeof(a), a) != 3 ||
        !equal_bytes(a, "C:\\", 4)) return 151;
    return 0;
}
