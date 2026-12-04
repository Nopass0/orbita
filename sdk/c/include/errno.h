#ifndef ORBITA_ERRNO_H
#define ORBITA_ERRNO_H

#define EINVAL 22
#define ERANGE 34

#ifdef __cplusplus
extern "C" {
#endif

/* Orbita's current C app ABI has one execution thread per image. */
extern int errno;

#ifdef __cplusplus
}
#endif

#endif
