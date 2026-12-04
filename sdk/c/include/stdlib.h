#ifndef ORBITA_STDLIB_H
#define ORBITA_STDLIB_H

#ifdef __cplusplus
extern "C" {
#endif

long strtol(const char *text, char **endptr, int base);
unsigned long strtoul(const char *text, char **endptr, int base);

#ifdef __cplusplus
}
#endif

#endif
