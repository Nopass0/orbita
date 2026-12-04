#ifndef ORBITA_FREESTANDING_CTYPE_H
#define ORBITA_FREESTANDING_CTYPE_H

#ifdef __cplusplus
extern "C" {
#endif

/* Fixed C-locale classification. Pass EOF or an unsigned char promoted
 * to int. Predicates return nonzero for a match and zero otherwise. */
int isalnum(int c);
int isalpha(int c);
int isblank(int c);
int iscntrl(int c);
int isdigit(int c);
int isgraph(int c);
int islower(int c);
int isprint(int c);
int ispunct(int c);
int isspace(int c);
int isupper(int c);
int isxdigit(int c);
/* Convert an ASCII letter to the requested case, otherwise return c. */
int tolower(int c);
int toupper(int c);

#ifdef __cplusplus
}
#endif

#endif
