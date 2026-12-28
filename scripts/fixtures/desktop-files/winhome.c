/* Freestanding Windows x64 console application. The input was written by
 * linhome. This program uses the Win32 file calls directly, without a CRT. */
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

static int write_bytes(HANDLE file, const char *data, DWORD length) {
    DWORD written;
    return WriteFile(file, data, length, &written, 0) && written == length;
}

static DWORD save(void) {
    static const char prefix[] = "windows:";
    static const char message[] = "windows saved\r\n";
    char bytes[128];
    DWORD n;
    U64 size;
    HANDLE file = CreateFileA("linresult", 0x80000000, 1, 0, 3, 0x80, 0);
    if (file == (HANDLE)-1) return 21;
    if (!ReadFile(file, bytes, sizeof(bytes), &n, 0) || n == 0 || n == sizeof(bytes)) return 22;
    if (!CloseHandle(file)) return 23;
    file = CreateFileW(L"winresult", 0x40000000, 1, 0, 1, 0x80, 0);
    if (file == (HANDLE)-1) return 24;
    if (!write_bytes(file, prefix, sizeof(prefix)-1)) return 25;
    if (!write_bytes(file, bytes, n)) return 26;
    if (!GetFileSizeEx(file, &size) || size != n + sizeof(prefix)-1) return 27;
    if (!CloseHandle(file)) return 28;
    return write_bytes(GetStdHandle(-11), message, sizeof(message)-1) ? 0 : 29;
}

void mainCRTStartup(void) {
    ExitProcess(save());
}
