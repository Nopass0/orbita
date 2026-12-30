/* Windows x64 caller. The old file and both of its path components
 * originate in the independent Linux writer. */
API int CreateDirectoryA(const char *, void *);
API int CreateDirectoryW(const unsigned short *, void *);
API int RemoveDirectoryA(const char *);
API int RemoveDirectoryW(const unsigned short *);
API int DeleteFileA(const char *);
API int DeleteFileW(const unsigned short *);

static DWORD check_tree(const char *bytes, DWORD length) {
    if (length != 22) return 110;
    if (RemoveDirectoryA("prior") || GetLastError() != 145) return 111;
    if (CreateDirectoryW(L"prior", 0) || GetLastError() != 183) return 112;
    if (!CreateDirectoryA("tree", 0) ||
        !CreateDirectoryW(L"C:\\tree\\kept", 0)) return 113;

    HANDLE old = CreateFileA("prior\\cache", 0x80000000, 0, 0, 3, 0x80, 0);
    if (old == (HANDLE)-1) return 114;
    char data[17], receipt[16];
    DWORD n;
    if (!ReadFile(old, data, sizeof(data), &n, 0) || n != 16) return 115;
    for (int i = 0; i < 16; ++i) {
        if (data[i] != bytes[6+i]) return 116;
        receipt[15-i] = data[i];
    }
    if (DeleteFileW(L"C:\\prior\\cache") || GetLastError() != 32) return 117;
    if (!CloseHandle(old) || !DeleteFileW(L"C:\\prior\\cache") ||
        !RemoveDirectoryA("prior")) return 118;

    if (!CreateDirectoryA("tree\\stage", 0)) return 119;
    HANDLE temp = CreateFileW(L"tree\\stage\\probe", 0x40000000, 0, 0, 1, 0x80, 0);
    if (temp == (HANDLE)-1 || !write_bytes(temp, data, n) || !CloseHandle(temp)) return 120;
    if (!DeleteFileA("tree\\stage\\probe") || !RemoveDirectoryW(L"tree\\stage")) return 121;
    if (RemoveDirectoryW(L"tree\\stage") || GetLastError() != 3) return 122;

    HANDLE saved = CreateFileW(L"tree\\kept\\receipt", 0x40000000, 0, 0, 1, 0x80, 0);
    if (saved == (HANDLE)-1 || !write_bytes(saved, receipt, n) || !CloseHandle(saved)) return 123;
    if (DeleteFileA("tree\\kept\\missing") || GetLastError() != 2) return 124;
    if (RemoveDirectoryA("tree\\kept") || GetLastError() != 145) return 125;
    return 0;
}
