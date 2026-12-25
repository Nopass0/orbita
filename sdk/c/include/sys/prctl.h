#ifndef ORBITA_SYS_PRCTL_H
#define ORBITA_SYS_PRCTL_H

#ifdef __cplusplus
extern "C" {
#endif

#define PR_CAPBSET_READ 23
#define PR_CAPBSET_DROP 24
#define PR_CAP_AMBIENT 47
#define PR_CAP_AMBIENT_IS_SET 1
#define PR_CAP_AMBIENT_RAISE 2
#define PR_CAP_AMBIENT_LOWER 3
#define PR_CAP_AMBIENT_CLEAR_ALL 4

/* Supported options: PR_CAPBSET_READ, PR_CAPBSET_DROP, PR_CAP_AMBIENT.
 * Unsupported options fail with EINVAL. */
int prctl(int option, ...);

#ifdef __cplusplus
}
#endif

#endif
