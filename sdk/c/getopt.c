/* POSIX getopt and GNU getopt_long for the freestanding Orbita SDK.
 *
 * The scanner stops at the first non-option (POSIX behaviour); GNU argument
 * permutation is not performed. Error text goes through orb_stderr_write so
 * the unit never depends on stdio streams. */
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <unistd.h>

#include "orbita.h"

char *optarg;
int optind = 1;
int opterr = 1;
int optopt;

static char *next_char;
static const char *program = "getopt";

static size_t text_length(const char *text) {
    size_t length = 0;
    while (text != NULL && text[length] != '\0') ++length;
    return length;
}

static size_t append(char *out, size_t cursor, size_t limit, const char *text) {
    const size_t length = text_length(text);
    for (size_t i = 0; i < length && cursor < limit; ++i) out[cursor++] = text[i];
    return cursor;
}

static void report_parts(const char *prefix, const char *name,
                         const char *suffix, char option) {
    char message[192];
    const size_t limit = sizeof message - 1;
    size_t cursor = 0;
    cursor = append(message, cursor, limit, program);
    cursor = append(message, cursor, limit, ": ");
    cursor = append(message, cursor, limit, prefix);
    if (name != NULL) cursor = append(message, cursor, limit, name);
    if (option != '\0' && cursor < limit) {
        message[cursor++] = '\'';
        message[cursor++] = option;
    }
    cursor = append(message, cursor, limit, suffix);
    if (cursor < limit) message[cursor++] = '\n';
    orb_stderr_write(message, cursor);
}

/* Common short-option scanner shared by getopt and getopt_long. */
static int short_option(int argc, char *const argv[], const char *optstring) {
    optarg = NULL;
    if (next_char == NULL || *next_char == '\0') {
        if (optind >= argc || argv[optind] == NULL) return -1;
        const char *argument = argv[optind];
        if (argument[0] != '-' || argument[1] == '\0') {
            if (optstring[0] == '-') {
                optarg = argv[optind++];
                return 1;
            }
            return -1;
        }
        if (argument[1] == '-' && argument[2] == '\0') {
            ++optind;
            return -1;
        }
        next_char = (char *)argument + 1;
    }
    const char option = *next_char++;
    const char *spec = strchr(optstring, option);
    if (option == ':' || spec == NULL) {
        optopt = (unsigned char)option;
        if (*next_char == '\0') {
            ++optind;
            next_char = NULL;
        }
        if (opterr && optstring[0] != ':') {
            report_parts("invalid option ", NULL, "'", option);
        }
        return '?';
    }
    if (spec[1] == ':') {
        const int optional = spec[2] == ':';
        if (*next_char != '\0') {
            optarg = next_char;
            ++optind;
            next_char = NULL;
        } else if (optional) {
            optarg = NULL;
            ++optind;
            next_char = NULL;
        } else if (optind + 1 < argc) {
            optarg = argv[optind + 1];
            optind += 2;
            next_char = NULL;
        } else {
            ++optind;
            next_char = NULL;
            optopt = (unsigned char)option;
            if (opterr) {
                report_parts("option requires an argument ", NULL, "'", option);
            }
            return optstring[0] == ':' ? ':' : '?';
        }
    } else if (*next_char == '\0') {
        ++optind;
        next_char = NULL;
    }
    return (unsigned char)option;
}

int getopt(int argc, char *const argv[], const char *optstring) {
    if (argc > 0 && argv != NULL && argv[0] != NULL) program = argv[0];
    if (optstring == NULL) return -1;
    return short_option(argc, argv, optstring);
}

static int long_error(int argc, char *const argv[], const char *prefix,
                      const char *name, const char *suffix,
                      const char *optstring) {
    if (opterr) {
        report_parts(prefix, name, suffix, '\0');
    }
    ++optind;
    next_char = NULL;
    (void)argc;
    (void)argv;
    return optstring != NULL && optstring[0] == ':' ? ':' : '?';
}

int getopt_long(int argc, char *const argv[], const char *optstring,
                const struct option *long_options, int *long_option_index) {
    if (argc > 0 && argv != NULL && argv[0] != NULL) program = argv[0];
    if (long_option_index != NULL) *long_option_index = -1;
    if (next_char == NULL || *next_char == '\0') {
        if (optind >= argc || argv[optind] == NULL) return -1;
        const char *argument = argv[optind];
        if (argument[0] == '-' && argument[1] == '-' && argument[2] != '\0') {
            const char *name = argument + 2;
            const char *value = NULL;
            size_t name_length = 0;
            while (name[name_length] != '\0' && name[name_length] != '=') {
                ++name_length;
            }
            if (name[name_length] == '=') value = name + name_length + 1;
            int match = -1;
            int matches = 0;
            if (long_options != NULL) {
                for (int index = 0; long_options[index].name != NULL; ++index) {
                    const char *candidate = long_options[index].name;
                    const size_t candidate_length = text_length(candidate);
                    int equal = candidate_length == name_length;
                    for (size_t i = 0; equal && i < name_length; ++i) {
                        if (candidate[i] != name[i]) equal = 0;
                    }
                    if (equal) {
                        match = index;
                        matches = 1;
                        break;
                    }
                    int prefix = candidate_length >= name_length;
                    for (size_t i = 0; prefix && i < name_length; ++i) {
                        if (candidate[i] != name[i]) prefix = 0;
                    }
                    if (prefix) {
                        match = index;
                        ++matches;
                    }
                }
            }
            char trimmed[128];
            size_t keep = name_length < sizeof trimmed - 1 ? name_length : sizeof trimmed - 1;
            for (size_t i = 0; i < keep; ++i) trimmed[i] = name[i];
            trimmed[keep] = '\0';
            if (matches != 1) {
                optopt = 0;
                return long_error(argc, argv,
                                  matches == 0 ? "unrecognized option '--"
                                               : "option '--",
                                  trimmed,
                                  matches == 0 ? "'" : "' is ambiguous",
                                  optstring);
            }
            const struct option *selected = &long_options[match];
            if (long_option_index != NULL) *long_option_index = match;
            if (selected->has_arg == no_argument) {
                if (value != NULL) {
                    if (opterr) report_parts("option '--", trimmed,
                                             "' doesn't allow an argument", '\0');
                    ++optind;
                    next_char = NULL;
                    return '?';
                }
                optarg = NULL;
            } else if (value != NULL) {
                optarg = (char *)value;
            } else if (selected->has_arg == required_argument) {
                if (optind + 1 >= argc) {
                    return long_error(argc, argv, "option '--", trimmed,
                                      "' requires an argument", optstring);
                }
                optarg = argv[optind + 1];
                ++optind;
            } else {
                optarg = NULL;
            }
            ++optind;
            next_char = NULL;
            if (selected->flag != NULL) {
                *selected->flag = selected->val;
                return 0;
            }
            return selected->val;
        }
    }
    return short_option(argc, argv, optstring);
}

int getopt_long_only(int argc, char *const argv[], const char *optstring,
                     const struct option *long_options, int *long_option_index) {
    (void)argc;
    (void)argv;
    (void)optstring;
    (void)long_options;
    (void)long_option_index;
    /* Long-only mode is not implemented; callers see end of options. */
    return -1;
}
