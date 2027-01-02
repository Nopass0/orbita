// Standalone console PE for both Windows ABIs. No CRT or host runner.
typedef __UINTPTR_TYPE__ Word;
typedef unsigned int Dword;
typedef unsigned short Short;
typedef struct {
    Short arch, reserved;
    Dword page;
    Word first, last, mask;
    Dword count, type, granularity;
    Short family, revision;
} SystemInfo;

_Static_assert(sizeof(SystemInfo) == (sizeof(Word) == 4 ? 36 : 48), "SYSTEM_INFO");
#define API __declspec(dllimport)
API void __stdcall GetSystemInfo(SystemInfo *);
API void __stdcall GetNativeSystemInfo(SystemInfo *);
API void __stdcall SetLastError(Dword);
API Dword __stdcall GetLastError(void);
API void *__stdcall VirtualAlloc(void *, Word, Dword, Dword);
API int __stdcall VirtualFree(void *, Word, Dword);
API void *__stdcall GetStdHandle(Dword);
API int __stdcall WriteFile(void *, const void *, Dword, Dword *, void *);
API __declspec(noreturn) void __stdcall ExitProcess(Dword);
void __cpuid(int registers[4], int function);
#ifdef REPORT_QUESTIONS
API int __stdcall MessageBoxA(void *, const char *, const char *, Dword);
API int __stdcall MessageBoxW(void *, const Short *, const Short *, Dword);
#endif

static char text[384];
static Dword length;

static void append(char c) {
    if (length == sizeof(text)) ExitProcess(10);
    text[length++] = c;
}

static void field(const char *name, Word value, Dword radix) {
    char digits[32];
    Dword n = 0;
    while (*name) append(*name++);
    do {
        digits[n++] = "0123456789ABCDEF"[value % radix];
        value /= radix;
    } while (value);
    while (n) append(digits[--n]);
}

void mainCRTStartup(void) {
    SystemInfo current, native;
    int registers[4];
    __cpuid(registers, 1);
    SetLastError(0x12345678);
    GetSystemInfo(&current);
    GetNativeSystemInfo(&native);
    if (GetLastError() != 0x12345678) ExitProcess(11);
    if (current.reserved || native.reserved || current.page != native.page ||
        current.mask != native.mask || current.count != native.count ||
        current.first != native.first || current.last != native.last ||
        current.granularity != native.granularity ||
        current.family != native.family || current.revision != native.revision)
        ExitProcess(12);
    if ((Word)&current < current.first || (Word)&native > current.last ||
        (Word)&mainCRTStartup < current.first || (Word)&mainCRTStartup > current.last)
        ExitProcess(13);
    if (!current.page || !current.granularity) ExitProcess(14);

    // Demand and touch both pages, then release by their original base.
    Word size = (Word)current.page + 1;
    volatile unsigned char *p = VirtualAlloc(0, size, 0x3000, 4);
    if (!p || (Word)p % current.granularity || (Word)p < current.first ||
        (Word)p > current.last || current.last - (Word)p < size - 1)
        ExitProcess(15);
    if (p[0] || p[current.page]) ExitProcess(16);
    p[0] = 17;
    p[current.page] = 19;
    if (p[0] != 17 || p[current.page] != 19) ExitProcess(17);
#ifdef REPORT_QUESTIONS
    // Two real USER32 calls. Leave both private pages and the report in
    // the original process's pages until the user answers each question.
    int detail = MessageBoxA(0, "Показать адреса памяти?", "Отчёт о системе", 0x24);
    if (detail != 6 && detail != 7) ExitProcess(20);
    if (p[0] != 17 || p[current.page] != 19) ExitProcess(21);
    p[0] = (unsigned char)detail;
    p[current.page] = (unsigned char)(detail + 42);
    const Short *prompt = detail == 6
        ? L"Выбран полный отчёт.\nПовторить проверку памяти?"
        : L"Выбран краткий отчёт.\nПовторить проверку памяти?";
    int again = MessageBoxW(0, prompt, L"Отчёт о системе", 0x45);
    if (again != 4 && again != 2) ExitProcess(22);
    if (p[0] != detail || p[current.page] != detail + 42) ExitProcess(23);
    Dword checks = 1;
    if (again == 4) {
        p[0] = 73;
        p[current.page] = 79;
        if (p[0] != 73 || p[current.page] != 79) ExitProcess(24);
        ++checks;
    }
#endif
    Word base = (Word)p;
    if (!VirtualFree((void *)p, 0, 0x8000)) ExitProcess(18);

    field("Windows x", sizeof(Word) == 4 ? 86 : 64, 10);
    field("  arch ", current.arch, 10);
    field("  native ", native.arch, 10);
    field("\nCPU ", current.count, 10);
    field("  mask 0x", current.mask, 16);
    field("  type ", current.type, 10);
    field(" / ", native.type, 10);
    field("\nPage ", current.page, 10);
    field("  granularity ", current.granularity, 10);
#ifdef REPORT_QUESTIONS
    field("\nAnswers ", (Dword)detail, 10);
    field(" / ", (Dword)again, 10);
    field("  checks ", checks, 10);
    if (detail == 6)
#endif
    {
        field("\nFirst 0x", current.first, 16);
        field("  last 0x", current.last, 16);
        field("\nVirtualAlloc 0x", base, 16);
    }
    field("\nCPUID 0x", (Dword)registers[0], 16);
    field("  family ", current.family, 10);
    field("  revision 0x", current.revision, 16);
    Dword written = 0;
    if (!WriteFile(GetStdHandle((Dword)-11), text, length, &written, 0) ||
        written != length) ExitProcess(19);
    ExitProcess(0);
}
