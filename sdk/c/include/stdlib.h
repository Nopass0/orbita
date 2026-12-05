#ifndef ORBITA_FREESTANDING_STDLIB_H
#define ORBITA_FREESTANDING_STDLIB_H

#ifdef __cplusplus
extern "C" {
#endif

/* C-locale integer conversions for base 0 or 2..36. Overflow consumes the
 * full digit run, saturates the result and sets errno to ERANGE. Orbita
 * reports EINVAL for an unsupported base. Only these C11 APIs are declared. */
long strtol(const char *input, char **end, int base);
unsigned long strtoul(const char *input, char **end, int base);
long long strtoll(const char *input, char **end, int base);
unsigned long long strtoull(const char *input, char **end, int base);

#ifdef __cplusplus
}
#endif

#endif
