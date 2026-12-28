/* SPDX-License-Identifier: MIT
 * A private offline Wayland command. The three frames certify three
 * measured writes through one open description, with input in between.
 * Filesystem setup, pixel checks and independent reads are in
 * scripts/qemu-wayland-folder.py. No elevated or network operation.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>
#include <wayland-client.h>
#include "xdg-shell.h"

static const char *const steps[] = {"opened\n", "appended\n", "saved\n"};
static const char all[] = "opened\nappended\nsaved\n";
static int file, copy;

static int begin(void) {
    char path[256], data[32];
    const char *home = getenv("HOME");
    if (!home || strcmp(home, "/home/user") || !getcwd(path, sizeof path) ||
        strcmp(path, home)) return 31;
    int seed = open("seed", O_RDONLY);
    if (seed < 0 || read(seed, data, sizeof data) != 9 ||
        memcmp(data, "fromshell", 9) || close(seed)) return 32;
    if (open("/home/user/outer", O_RDONLY) >= 0 || errno != ENOENT) return 33;
    file = open("turns", O_CREAT | O_EXCL | O_RDWR, 0600);
    if (file < 0 || (copy = dup(file)) < 0) return 34;
    return 0;
}

static int record(unsigned phase) {
    size_t count = strlen(steps[phase]);
    size_t end = count;
    for (unsigned i = 0; i < phase; ++i) end += strlen(steps[i]);
    char data[sizeof all];
    struct stat status;
    int fd = phase == 1 ? copy : file;
    if (lseek(fd, 0, SEEK_CUR) != (off_t)(end - count)) return 35;
    if (write(fd, steps[phase], count) != (ssize_t)count || fsync(fd)) return 36;
    if (fstat(file, &status) || !S_ISREG(status.st_mode) ||
        status.st_size != (off_t)end || (status.st_mode & 0777) != 0600) return 37;
    if (pread(copy, data, sizeof data, 0) != (ssize_t)end ||
        memcmp(data, all, end) || lseek(file, 0, SEEK_CUR) != (off_t)end) return 38;
    return 0;
}

enum { WIDTH = 960, HEIGHT = 600, PIXELS = WIDTH * HEIGHT };
static struct wl_compositor *compositor;
static struct wl_shm *shm;
static struct wl_seat *seat;
static struct xdg_wm_base *shell;
static unsigned clicks, configured, closed;

static void global(void *data, struct wl_registry *reg, uint32_t name,
                   const char *iface, uint32_t version) {
    (void)data; (void)version;
    if (!strcmp(iface, "wl_compositor"))
        compositor = wl_registry_bind(reg, name, &wl_compositor_interface, 1);
    if (!strcmp(iface, "wl_shm"))
        shm = wl_registry_bind(reg, name, &wl_shm_interface, 1);
    if (!strcmp(iface, "wl_seat"))
        seat = wl_registry_bind(reg, name, &wl_seat_interface, 1);
    if (!strcmp(iface, "xdg_wm_base"))
        shell = wl_registry_bind(reg, name, &xdg_wm_base_interface, 1);
}

static void removed(void *data, struct wl_registry *reg, uint32_t name) {
    (void)data; (void)reg; (void)name;
}

static void ping(void *data, struct xdg_wm_base *wm, uint32_t serial) {
    (void)data;
    xdg_wm_base_pong(wm, serial);
}

static void configure(void *data, struct xdg_surface *surface, uint32_t serial) {
    (void)data;
    xdg_surface_ack_configure(surface, serial);
    configured = 1;
}

static void resize(void *data, struct xdg_toplevel *top, int32_t width,
                   int32_t height, struct wl_array *states) {
    (void)data; (void)top; (void)width; (void)height; (void)states;
}

static void closing(void *data, struct xdg_toplevel *top) {
    (void)data; (void)top;
    closed = 1;
}

static void enter(void *data, struct wl_pointer *p, uint32_t serial,
                  struct wl_surface *s, wl_fixed_t x, wl_fixed_t y) {
    (void)data; (void)p; (void)serial; (void)s; (void)x; (void)y;
}

static void leave(void *data, struct wl_pointer *p, uint32_t serial, struct wl_surface *s) {
    (void)data; (void)p; (void)serial; (void)s;
}

static void motion(void *data, struct wl_pointer *p, uint32_t time, wl_fixed_t x, wl_fixed_t y) {
    (void)data; (void)p; (void)time; (void)x; (void)y;
}

static void button(void *data, struct wl_pointer *p, uint32_t serial, uint32_t time,
                   uint32_t key, uint32_t state) {
    (void)data; (void)p; (void)serial; (void)time;
    if (key == 0x110 && state == WL_POINTER_BUTTON_STATE_RELEASED) ++clicks;
}

static void axis(void *data, struct wl_pointer *p, uint32_t time, uint32_t id, wl_fixed_t value) {
    (void)data; (void)p; (void)time; (void)id; (void)value;
}

static const struct wl_registry_listener registry_events = {global, removed};
static const struct xdg_wm_base_listener shell_events = {ping};
static const struct xdg_surface_listener surface_events = {configure};
static const struct xdg_toplevel_listener top_events = {.configure = resize, .close = closing};
static const struct wl_pointer_listener pointer_events = {
    .enter = enter, .leave = leave, .motion = motion, .button = button, .axis = axis
};

/* Test-only raster. Keep the data panel wide enough for the external
 * color measurement to tolerate the glyphs and the actual mouse pointer. */
static void box(uint32_t *dst, int x, int y, int w, int h, uint32_t color) {
    for (int j = 0; j < h; ++j)
        for (int i = 0; i < w; ++i) dst[(y + j) * WIDTH + x + i] = color;
}

static void label(uint32_t *dst, int x, int y, const char *text, int scale,
                  uint32_t color) {
    static const unsigned char font[][7] = {
        {14,17,17,31,17,17,17}, {30,17,17,30,17,17,30}, {15,16,16,16,16,16,15},
        {30,17,17,17,17,17,30}, {31,16,16,30,16,16,31}, {31,16,16,30,16,16,16},
        {15,16,16,23,17,17,15}, {17,17,17,31,17,17,17}, {31,4,4,4,4,4,31},
        {7,2,2,2,2,18,12}, {17,18,20,24,20,18,17}, {16,16,16,16,16,16,31},
        {17,27,21,21,17,17,17}, {17,25,25,21,19,19,17}, {14,17,17,17,17,17,14},
        {30,17,17,30,16,16,16}, {14,17,17,17,21,18,13}, {30,17,17,30,20,18,17},
        {15,16,16,14,1,1,30}, {31,4,4,4,4,4,4}, {17,17,17,17,17,17,14},
        {17,17,17,17,17,10,4}, {17,17,17,21,21,21,10}, {17,17,10,4,10,17,17},
        {17,17,10,4,4,4,4}, {31,1,2,4,8,16,31}
    };
    for (; *text; ++text, x += 6 * scale) {
        if (*text < 'A' || *text > 'Z') continue;
        for (int j = 0; j < 7; ++j)
            for (int i = 0; i < 5; ++i)
                if (font[*text - 'A'][j] & (16u >> i))
                    box(dst, x + i * scale, y + j * scale, scale, scale, color);
    }
}

static void paint(uint32_t *dst, unsigned phase, int remote) {
    const uint32_t local[] = {0x2454c5, 0x7145b7, 0x10755f};
    const uint32_t peer[] = {0x095eb2, 0x893e85, 0x076668};
    const uint32_t *colors = remote ? peer : local;
    const char *const titles[] = {"FILE OPENED", "DATA APPENDED", "FILE SAVED"};
    const char *const labels[] = {"OPEN", "APPEND", "SAVE"};
    box(dst, 0, 0, WIDTH, HEIGHT, 0xf3f6fb);
    label(dst, 72, 56, "ORBITA   LIVE FOLDER", 4, 0x17263b);
    label(dst, 72, 108, remote ? "ONE FILE   TWO PROCESSES" :
                             "ONE FILE   TWO DESCRIPTORS", 2, 0x4f6080);
    box(dst, 72, 168, 816, 262, colors[phase]);
    const char *title = titles[phase];
    label(dst, 480 - (int)strlen(title) * 15, 281, title, 5, 0xffffff);
    for (unsigned i = 0; i < 3; ++i) {
        int x = 72 + i * 276;
        uint32_t ink = i <= phase ? colors[phase] : 0xa0abc0;
        box(dst, x, 456, 264, 8, ink);
        label(dst, x, 480, labels[i], 3, ink);
    }
    label(dst, 72, 548, phase == 2 ? "CLICK TO CLOSE" : "CLICK TO CONTINUE", 2, 0x4f6080);
}

/* Keep the only shared mapping alive in the child through the last
 * release. Pipes ensure each paint starts after the parent's munmap and
 * completes before the corresponding Wayland commit. */
static int render(uint32_t *pixels, int commands, int ready) {
    if (close(file) || close(copy)) return 41;
    for (unsigned i = 0; i < 3; ++i) {
        unsigned char request;
        if (read(commands, &request, 1) != 1 || request != i) return 42;
        paint(pixels + i * PIXELS, i, 1);
        if (write(ready, &request, 1) != 1) return 43;
    }
    unsigned char end;
    return read(commands, &end, 1) == 1 && end == 3 ? 0 : 44;
}

int main(int argc, char **argv) {
    int split = argc == 2 && !strcmp(argv[1], "--renderer");
    if (argc != 1 && !split) return 10;
    int error = begin();
    if (error) return error;
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) return 11;
    struct wl_registry *reg = wl_display_get_registry(display);
    if (!reg || wl_registry_add_listener(reg, &registry_events, NULL) ||
        wl_display_roundtrip(display) < 0 || !compositor || !shm || !shell || !seat) return 12;
    struct wl_pointer *pointer = wl_seat_get_pointer(seat);
    struct wl_surface *surface = wl_compositor_create_surface(compositor);
    if (!pointer || !surface || wl_pointer_add_listener(pointer, &pointer_events, NULL) ||
        xdg_wm_base_add_listener(shell, &shell_events, NULL)) return 13;
    struct xdg_surface *xdg = xdg_wm_base_get_xdg_surface(shell, surface);
    if (!xdg || xdg_surface_add_listener(xdg, &surface_events, NULL)) return 14;
    struct xdg_toplevel *top = xdg_surface_get_toplevel(xdg);
    if (!top || xdg_toplevel_add_listener(top, &top_events, NULL)) return 15;
    wl_surface_commit(surface);
    while (!configured && !closed)
        if (wl_display_dispatch(display) < 0) return 16;

    /* A separate buffer per state keeps published pixels immutable. */
    int fd = memfd_create("folder", MFD_CLOEXEC);
    int size = 3 * PIXELS * 4;
    if (fd < 0 || ftruncate(fd, size)) return 17;
    uint32_t *pixels = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (pixels == MAP_FAILED) return 18;
    struct wl_shm_pool *pool = wl_shm_create_pool(shm, fd, size);
    if (!pool) return 19;
    if (close(fd)) return 20;
    int commands[2], ready[2];
    pid_t child = 0;
    if (split) {
        if (pipe(commands) || pipe(ready) || (child = fork()) < 0) return 45;
        if (!child) {
            if (close(commands[1]) || close(ready[0])) _exit(46);
            _exit(render(pixels, commands[0], ready[1]));
        }
        if (close(commands[0]) || close(ready[1]) || munmap(pixels, size)) return 47;
        /* The same virtual address in the submitting process contains no
         * valid frame. A stale file snapshot is all zeros as well. */
        if (mmap(pixels, size, PROT_READ | PROT_WRITE,
                 MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE, -1, 0) != pixels) return 48;
        memset(pixels, 0xcc, size);
    }
    for (unsigned i = 0; i < 3; ++i) {
        error = record(i);
        if (error) return error;
        struct wl_buffer *buffer = wl_shm_pool_create_buffer(
            pool, i * PIXELS * 4, WIDTH, HEIGHT, WIDTH * 4, WL_SHM_FORMAT_XRGB8888);
        if (!buffer) return 24;
        if (split) {
            unsigned char step = i, ack;
            if (write(commands[1], &step, 1) != 1 ||
                read(ready[0], &ack, 1) != 1 || ack != step) return 49;
        } else {
            paint(pixels + i * PIXELS, i, 0);
        }
        wl_surface_attach(surface, buffer, 0, 0);
        wl_surface_damage(surface, 0, 0, WIDTH, HEIGHT);
        wl_surface_commit(surface);
        while (clicks == i && !closed)
            if (wl_display_dispatch(display) < 0) return 25;
        if (closed || clicks != i + 1) return 26;
        wl_buffer_destroy(buffer);
    }
    if (split) {
        unsigned char end = 3;
        int status;
        if (write(commands[1], &end, 1) != 1 || waitpid(child, &status, 0) != child ||
            !WIFEXITED(status) || WEXITSTATUS(status)) return 50;
        if (close(commands[1]) || close(ready[0])) return 51;
    }
    if (close(file) || close(copy)) return 39;
    wl_shm_pool_destroy(pool);
    wl_display_disconnect(display);
    return 0;
}
