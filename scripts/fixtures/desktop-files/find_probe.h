/* Real names from the active directory. The narrow name is used directly
 * by CreateFileA. The record and the bytes returned by ReadFile must agree. */
typedef struct {
    DWORD attributes, times[6], high, low, reserved[2];
    char name[260], alternate[14];
} NarrowEntry;
_Static_assert(sizeof(NarrowEntry) == 320, "WIN32_FIND_DATAA");
API HANDLE FindFirstFileA(const char *, NarrowEntry *);
API HANDLE FindFirstFileExA(const char *, DWORD, NarrowEntry *, DWORD, void *, DWORD);
API int FindNextFileA(HANDLE, NarrowEntry *);
API int FindClose(HANDLE);
#ifndef WIN_TREE_PROBE
API int DeleteFileA(const char *);
#endif

#ifdef WIN_FIND_MIXED
typedef struct {
    DWORD attributes, times[6], high, low, reserved[2];
    unsigned short name[260], alternate[14];
} WideEntry;
_Static_assert(sizeof(WideEntry) == 592, "WIN32_FIND_DATAW");
API HANDLE FindFirstFileExW(const unsigned short *, DWORD, WideEntry *, DWORD, void *, DWORD);
API int FindNextFileW(HANDLE, WideEntry *);

/* Each search must return the two different entries even when the next
 * call changes encoding. Do not assume a particular directory order. */
static int mixed_pair(const NarrowEntry *a, const WideEntry *w) {
    if (a->attributes != 0x80 || w->attributes != 0x80 || a->high || w->high ||
        a->alternate[0] || w->alternate[0]) return 0;
    if (a->low == 16 && w->low == 1)
        return equal_bytes(a->name, "файл.txt", sizeof("файл.txt")) &&
               equal_bytes(w->name, L"файл2.txt", sizeof(L"файл2.txt"));
    return a->low == 1 && w->low == 16 &&
           equal_bytes(a->name, "файл2.txt", sizeof("файл2.txt")) &&
           equal_bytes(w->name, L"файл.txt", sizeof(L"файл.txt"));
}

static DWORD check_mixed_search(void) {
    struct { NarrowEntry record; DWORD tail; } a;
    struct { WideEntry record; DWORD tail; } w;
    a.tail = 0xabcdef12;
    w.tail = 0x1234abcd;
    HANDLE scan = FindFirstFileA("ФАЙЛ*.TXT", &a.record);
    if (scan == (HANDLE)-1 || !FindNextFileW(scan, &w.record) ||
        !mixed_pair(&a.record, &w.record) || FindNextFileA(scan, &a.record) ||
        GetLastError() != 18 || !FindClose(scan) ||
        a.tail != 0xabcdef12 || w.tail != 0x1234abcd) return 177;
    a.record.attributes = w.record.attributes = 0;
    a.record.name[0] = w.record.name[0] = 0;
    scan = FindFirstFileExW(L"ФАЙЛ*.TXT", 1, &w.record, 0, 0, 2);
    if (scan == (HANDLE)-1 || !FindNextFileA(scan, &a.record) ||
        !mixed_pair(&a.record, &w.record) || FindNextFileW(scan, &w.record) ||
        GetLastError() != 18 || !FindClose(scan) ||
        a.tail != 0xabcdef12 || w.tail != 0x1234abcd) return 178;
    return 0;
}
#endif

static DWORD check_utf8_search(const char *seed) {
    static const char main_name[] = "файл.txt";
    static const char extra[] = "файл2.txt";
    HANDLE file = CreateFileA(extra, 0x40000000, 0, 0, 1, 0x80, 0);
    if (file == (HANDLE)-1 || !write_bytes(file, seed, 1) || !CloseHandle(file)) return 165;

    struct { NarrowEntry record; DWORD tail; } out;
    out.tail = 0xabcdef12;
    HANDLE scan = FindFirstFileA("ФАЙЛ*.TXT", &out.record);
    if (scan == (HANDLE)-1) return 166;
    DWORD seen = 0;
    do {
        if (out.record.attributes != 0x80 || out.record.alternate[0] ||
            out.record.high || out.tail != 0xabcdef12) return 167;
        if (equal_bytes(out.record.name, main_name, sizeof(main_name))) {
            if (seen & 1 || out.record.low != 16) return 168;
            seen |= 1;
            file = CreateFileA(out.record.name, 0x80000000, 7, 0, 3, 0x80, 0);
            char bytes[17];
            DWORD n;
            if (file == (HANDLE)-1 || !ReadFile(file, bytes, sizeof(bytes), &n, 0) ||
                n != 16 || !equal_bytes(bytes, seed, n) || !CloseHandle(file)) return 169;
        } else {
            if (seen & 2 || out.record.low != 1 ||
                !equal_bytes(out.record.name, extra, sizeof(extra))) return 170;
            seen |= 2;
        }
    } while (FindNextFileA(scan, &out.record));
    if (seen != 3 || GetLastError() != 18 || !FindClose(scan)) return 171;

    scan = FindFirstFileExA("ФАЙЛ?.TXT", 1, &out.record, 0, 0, 2);
    if (scan == (HANDLE)-1 || out.record.low != 1 || out.tail != 0xabcdef12 ||
        !equal_bytes(out.record.name, extra, sizeof(extra)) ||
        FindNextFileA(scan, &out.record) || GetLastError() != 18 ||
        !FindClose(scan)) return 172;
#ifdef WIN_FIND_MIXED
    DWORD error = check_mixed_search();
    if (error) return error;
#endif
    return DeleteFileA(extra) ? 0 : 173;
}
