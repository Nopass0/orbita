/* Match the live Linux input against words typed at the Orbita terminal.
 * Each binary imports only the command-line functions under test. */
#if WIN_ARGUMENT_PROBE == 1
#define COMMAND_REPORT " line A"
API const char *GetCommandLineA(void);
#else
API const unsigned short *GetCommandLineW(void);
#if WIN_ARGUMENT_PROBE == 2
#define COMMAND_REPORT " line W"
#elif WIN_ARGUMENT_PROBE == 4
#define COMMAND_REPORT " lines A W"
API const char *GetCommandLineA(void);
#else
#if WIN_ARGUMENT_PROBE == 5
#define COMMAND_REPORT " tab A W 5"
API const char *GetCommandLineA(void);
#else
#define COMMAND_REPORT " argv 4"
#endif
API unsigned short **CommandLineToArgvW(const unsigned short *, int *);

static int same_word(const unsigned short *word, const char *text) {
    if (!word) return 0;
    while (*text)
        if (*word++ != (unsigned char)*text++) return 0;
    return !*word;
}
#endif
#endif

static DWORD check_arguments(const char *input, DWORD n) {
    static const char prefix[] = "winhome.exe ";
#if WIN_ARGUMENT_PROBE == 5
    static const char suffix[] = " \"two words\" \"two\twords\" \"\"";
#else
    static const char suffix[] = " \"two words\" \"\"";
#endif
    if (n != 22) return 152;
    const char *seed = input + 6;
#if WIN_ARGUMENT_PROBE == 1
    const char *line = GetCommandLineA();
#else
    const unsigned short *line = GetCommandLineW();
#endif
    if (!line) return 153;
    DWORD cursor = 0;
    for (DWORD i = 0; i < sizeof(prefix)-1; ++i)
        if (line[cursor++] != prefix[i]) return 154;
    for (DWORD i = 0; i < 16; ++i)
        if (line[cursor++] != seed[i]) return 155;
    for (DWORD i = 0; i < sizeof(suffix); ++i)
        if (line[cursor++] != suffix[i]) return 156;
#if WIN_ARGUMENT_PROBE == 4 || WIN_ARGUMENT_PROBE == 5
    // The live challenge is ASCII. Both buffers must contain every
    // character, separator, quote and terminator of the same command.
    const char *narrow = GetCommandLineA();
    if (!narrow || (const void *)narrow == (const void *)line) return 174;
    for (DWORD i = 0; i < cursor; ++i)
        if ((unsigned char)narrow[i] != line[i]) return 175;
#endif
#if WIN_ARGUMENT_PROBE == 3 || WIN_ARGUMENT_PROBE == 5
    int count = 0;
    unsigned short **words = CommandLineToArgvW(line, &count);
    enum { argc = WIN_ARGUMENT_PROBE == 5 ? 5 : 4 };
    if (!words || count != argc || words[argc] || !words[1]) return 157;
    if (!same_word(words[0], "winhome.exe") || !same_word(words[2], "two words") ||
        !same_word(words[argc-1], "")) return 158;
#if WIN_ARGUMENT_PROBE == 5
    if (!same_word(words[3], "two\twords")) return 176;
#endif
    for (DWORD i = 0; i < 16; ++i)
        if (words[1][i] != (unsigned char)seed[i]) return 159;
    if (words[1][16]) return 160;
#endif
    return 0;
}
