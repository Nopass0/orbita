#ifndef ORBITA_FREESTANDING_FNMATCH_H
#define ORBITA_FREESTANDING_FNMATCH_H

#ifdef __cplusplus
extern "C" {
#endif

/* POSIX shell pattern matching. */
#define FNM_NOMATCH 1
#define FNM_PATHNAME 1
#define FNM_NOESCAPE 2
#define FNM_PERIOD 4
/* GNU extensions supported by this subset. */
#define FNM_LEADING_DIR 8
#define FNM_CASEFOLD 16
#define FNM_FILE_NAME FNM_PATHNAME

/* Return 0 when string matches pattern, FNM_NOMATCH otherwise.
 *
 * FNM_PATHNAME: '*'/'?'/brackets never match '/'. FNM_NOESCAPE: backslash
 * is literal. FNM_PERIOD: a leading '.' must be matched explicitly, also
 * after every '/' under FNM_PATHNAME. FNM_LEADING_DIR: the string may end
 * after a complete leading directory sequence. FNM_CASEFOLD: ASCII case
 * folding. Bracket expressions support ranges, '!'/'^' negation and the
 * POSIX classes [:alnum:] [:alpha:] [:blank:] [:cntrl:] [:digit:] [:graph:]
 * [:lower:] [:print:] [:punct:] [:space:] [:upper:] [:xdigit:].
 * Collating symbols ([.x.]) and equivalence classes ([=x=]) are not
 * interpreted; they are compared as literal characters. */
int fnmatch(const char *pattern, const char *string, int flags);

#ifdef __cplusplus
}
#endif

#endif
