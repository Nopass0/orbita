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
#if defined(REPORT_SPLIT) && !defined(REPORT_QUESTIONS)
#error REPORT_SPLIT needs both dialog callbacks
#endif
#ifdef REPORT_QUESTIONS
API int __stdcall MessageBoxA(void *, const char *, const char *, Dword);
API int __stdcall MessageBoxW(void *, const Short *, const Short *, Dword);
#endif

#ifdef REPORT_QUERY
#ifndef REPORT_SPLIT
#error REPORT_QUERY needs split memory
#endif
typedef struct {
    Word base, allocation;
    Dword initial;
    Word bytes;
    Dword state, protect, kind;
} MemoryInfo;
_Static_assert(sizeof(MemoryInfo) == (sizeof(Word) == 4 ? 28 : 48), "MEMORY_BASIC_INFORMATION");
API Word __stdcall VirtualQuery(const void *, MemoryInfo *, Word);

enum { COMMIT = 0x1000, RESERVE = 0x2000, FREE = 0x10000, PRIVATE = 0x20000,
       IMAGE = 0x1000000, RW = 4, RX = 0x20 };
static volatile Dword queries;

static void query(Word at, Word allocation, Word size, Dword state, Dword rights, Dword kind) {
    MemoryInfo info;
    if (VirtualQuery((void *)at, &info, sizeof(info)) != sizeof(info)) ExitProcess(34);
    if (info.base != (at & ~(Word)4095) || !info.bytes || info.bytes % 4096 ||
        info.state != state || info.protect != rights || info.kind != kind ||
        info.initial != (state == RESERVE ? RW : rights)) ExitProcess(35);
    if (size) {
        if (info.allocation != allocation || info.bytes != size) ExitProcess(36);
    } else if (!info.allocation || info.allocation > info.base) ExitProcess(37);
    ++queries;
}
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

    // Touch both pages, then release by the original reservation base.
#ifdef REPORT_SPLIT
    // Quicktags starts by asking for a range larger than this arena.
    // A normal refusal must allow the program to retry with a smaller size.
    Word large = sizeof(Word) == 4 ? (Word)1 << 30 : (Word)(64ULL << 30);
    if (VirtualAlloc(0, large, 0x2000, 4) || GetLastError() != 8) ExitProcess(25);
    Word size = (Word)5 * current.page;
#define SECOND_OFFSET ((Word)2 * current.page)
    volatile unsigned char *p = VirtualAlloc(0, size, 0x2000, 4);
#ifdef REPORT_QUERY
    if (!p || current.page != 4096) ExitProcess(38);
    query((Word)p + 1, (Word)p, size, RESERVE, 0, PRIVATE);
    query((Word)&current, 0, 0, COMMIT, RW, PRIVATE);
    query((Word)&mainCRTStartup, 0, 0, COMMIT, RX, IMAGE);
#endif
    if (!p || VirtualAlloc((void *)(p + current.page - 1), 1, 0x1000, 4) != p ||
        VirtualAlloc((void *)(p + SECOND_OFFSET + 17), 1, 0x1000, 4) != p + SECOND_OFFSET)
        ExitProcess(26);
#ifdef REPORT_QUERY
    query((Word)p, (Word)p, current.page, COMMIT, RW, PRIVATE);
    query((Word)p + current.page, (Word)p, current.page, RESERVE, 0, PRIVATE);
    query((Word)p + SECOND_OFFSET + 17, (Word)p, current.page, COMMIT, RW, PRIVATE);
    query((Word)p + 3 * current.page, (Word)p, 2 * current.page, RESERVE, 0, PRIVATE);
#endif
#else
    Word size = (Word)current.page + 1;
#define SECOND_OFFSET current.page
    volatile unsigned char *p = VirtualAlloc(0, size, 0x3000, 4);
#endif
    if (!p || (Word)p % current.granularity || (Word)p < current.first ||
        (Word)p > current.last || current.last - (Word)p < size - 1)
        ExitProcess(15);
    if (p[0] || p[SECOND_OFFSET]) ExitProcess(16);
    p[0] = 17;
    p[SECOND_OFFSET] = 19;
    if (p[0] != 17 || p[SECOND_OFFSET] != 19) ExitProcess(17);
#ifdef REPORT_QUESTIONS
    // Two real USER32 calls. Leave both private pages and the report in
    // the original process's pages until the user answers each question.
    int detail = MessageBoxA(0, "Показать адреса памяти?", "Отчёт о системе", 0x24);
    if (detail != 6 && detail != 7) ExitProcess(20);
    if (p[0] != 17 || p[SECOND_OFFSET] != 19) ExitProcess(21);
#ifdef REPORT_SPLIT
    // Bridge two live pages. The middle one is fresh, both ends retain data.
    if (VirtualAlloc((void *)(p + current.page - 1), current.page + 2, 0x1000, 4) != p ||
        p[0] != 17 || p[current.page] || p[SECOND_OFFSET] != 19) ExitProcess(27);
    p[current.page] = 43;
#ifdef REPORT_QUERY
    if (queries != 7) ExitProcess(39);
    query((Word)p + 17, (Word)p, 3 * current.page, COMMIT, RW, PRIVATE);
#endif
#endif
    p[0] = (unsigned char)detail;
    p[SECOND_OFFSET] = (unsigned char)(detail + 42);
    const Short *prompt = detail == 6
        ? L"Выбран полный отчёт.\nПовторить проверку памяти?"
        : L"Выбран краткий отчёт.\nПовторить проверку памяти?";
    int again = MessageBoxW(0, prompt, L"Отчёт о системе", 0x45);
    if (again != 4 && again != 2) ExitProcess(22);
    if (p[0] != detail || p[SECOND_OFFSET] != detail + 42) ExitProcess(23);
    Dword checks = 1;
    if (again == 4) {
        p[0] = 73;
        p[SECOND_OFFSET] = 79;
        if (p[0] != 73 || p[SECOND_OFFSET] != 79) ExitProcess(24);
        ++checks;
    }
#endif
    Word base = (Word)p;
#ifdef REPORT_SPLIT
    // The new root must still know the whole reservation, including holes.
    Word final_page = 2 * SECOND_OFFSET;
#ifdef REPORT_QUERY
    if (queries != 8) ExitProcess(40);
    query(base + current.page + 1, base, 2 * current.page, COMMIT, RW, PRIVATE);
#endif
    if (p[current.page] != 43 ||
        VirtualAlloc((void *)(p + final_page + 37), 1, 0x1000, 4) != p + final_page ||
        p[final_page]) ExitProcess(28);
    p[final_page] = 83;
#ifdef REPORT_QUERY
    query(base + 3 * current.page, base, current.page, RESERVE, 0, PRIVATE);
    query(base + size - 1, base, current.page, COMMIT, RW, PRIVATE);
#endif
    if (VirtualAlloc((void *)(p + size - 1), 2, 0x1000, 4) || GetLastError() != 487)
        ExitProcess(29);
    if (VirtualFree((void *)(p + final_page), 0, 0x8000) || GetLastError() != 487 ||
        p[final_page] != 83 || p[current.page] != 43) ExitProcess(30);
#endif
    if (!VirtualFree((void *)p, 0, 0x8000)) ExitProcess(18);
#ifdef REPORT_SPLIT
#ifdef REPORT_QUERY
    query(base, 0, current.last - base + 1, FREE, 0, 0);
#endif
    if (VirtualAlloc((void *)base, 1, 0x1000, 4) || GetLastError() != 487)
        ExitProcess(31);
    p = VirtualAlloc(0, size, 0x1000, 4);
    if ((Word)p != base) ExitProcess(32);
#ifdef REPORT_QUERY
    query((Word)p, base, size, COMMIT, RW, PRIVATE);
    if (queries != 13) ExitProcess(41);
#endif
    Word reset = 0;
    for (Word i = 0; i < size; i += current.page)
        if (!p[i]) ++reset;
    if (reset != 5 || !VirtualFree((void *)p, 0, 0x8000)) ExitProcess(33);
#endif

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
#ifdef REPORT_SPLIT
    field("\nReserved ", size / current.page, 10);
    field("  reset ", reset, 10);
#ifdef REPORT_QUERY
    field("  queries ", queries, 10);
#endif
#endif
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
