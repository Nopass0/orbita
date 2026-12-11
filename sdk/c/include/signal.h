#ifndef ORBITA_FREESTANDING_SIGNAL_H
#define ORBITA_FREESTANDING_SIGNAL_H

#ifdef __cplusplus
extern "C" {
#endif

/* Integer that can be read or written atomically with respect to signal
 * handlers. The SDK is single-threaded, so plain int storage suffices. */
typedef int sig_atomic_t;

/* Conventional x86-64 Linux numbers. Orbita is not POSIX and does not
 * promise a binary-compatible signal ABI; these values are the SDK's own. */
#define SIGINT 2
#define SIGILL 4
#define SIGABRT 6
#define SIGFPE 8
#define SIGSEGV 11
#define SIGTERM 15

#define SIG_DFL ((void (*)(int))0)
#define SIG_IGN ((void (*)(int))1)
#define SIG_ERR ((void (*)(int))-1)

/* Install handler for signo and return the previous handler. Valid signals
 * are SIGINT, SIGILL, SIGABRT, SIGFPE, SIGSEGV and SIGTERM; SIG_DFL installs
 * the default action, SIG_IGN ignores the signal and any other non-SIG_ERR
 * pointer is a synchronous C handler. Returns SIG_ERR for an unsupported
 * signal, SIG_ERR as the handler, or when the bounded table is full.
 * Delivery is synchronous in raise; no masks or asynchronous delivery. */
void (*signal(int signo, void (*handler)(int)))(int);

/* Invoke signo's installed action synchronously in the caller's context.
 * A handler is called with signo and stays installed afterwards; SIG_IGN
 * does nothing; the default action terminates the process through abort()
 * (134), including for SIGINT and SIGTERM because there is no asynchronous
 * delivery. Returns zero when the action ran and nonzero for an unsupported
 * signal. */
int raise(int signo);

#ifdef __cplusplus
}
#endif

#endif
