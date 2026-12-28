// SPDX-License-Identifier: GPL-2.0-or-later
// Host-only measurement of a fixed virtual image window. No guest bytes,
// register contents, virtual addresses or instruction text are exported.
#define _POSIX_C_SOURCE 200809L
#include <qemu-plugin.h>
#if QEMU_PLUGIN_VERSION != 4
#error "Use the QEMU 10 plugin API version 4"
#endif
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

QEMU_PLUGIN_EXPORT int qemu_plugin_version = QEMU_PLUGIN_VERSION;
enum {
    PAGE = 4096, FIRST_RO = 40924, FIRST_RW = 64352, PAGES = 67792,
    ENTRY_PAGE = 3090, BLOCK = 256 << 10, BLOCKS = 1354, TABLE_SECTORS = 85,
    MEMBER = 75679744, DIRECTORY = 271641024, DIRECTORY_LEN = 87,
    READ = 1, WRITE = 2, EXEC = 4
};
#define WINDOW_LO (80ULL << 39)
#define WINDOW_HI (112ULL << 39)
#define BASE (WINDOW_LO + PAGE)
#define LENGTH ((uint64_t)PAGES * PAGE)
static uint8_t touched[PAGES];
static struct qemu_plugin_scoreboard *fetches;
static FILE *serial, *result;
static const char *serial_path;
static bool pinned, inventory, verified, started, finished, invalid;
static uint64_t translations, before_start;

struct totals {
    unsigned any, read, written, executed, zero, partial, seam;
    unsigned text, ro, rw, altered, nontext;
    unsigned blocks, directory_blocks, runs, sectors;
    unsigned phdr, entry;
};

// These bounds and the single-page displacement of the last segment
// were checked against all pages of the pinned ORBIMG3. Only the set of
// intersected profile blocks survives this calculation, never their IDs.
static void include(bool *blocks, unsigned start, unsigned end)
{
    if (start >= end) return;
    blocks[(MEMBER + start) / BLOCK] = true;
    blocks[(MEMBER + end - 1) / BLOCK] = true;
}

static struct totals summarize(const uint64_t *executed)
{
    bool blocks[BLOCKS] = {false};
    struct totals t = {0};
    for (unsigned p = 0; p < PAGES; p++) {
        unsigned flags = touched[p] | (executed[p] ? EXEC : 0);
        if (!flags) continue;
        t.any++;
        t.read += !!(flags & READ);
        t.written += !!(flags & WRITE);
        t.executed += !!(flags & EXEC);
        t.text += p < FIRST_RO;
        t.ro += FIRST_RO <= p && p < FIRST_RW;
        t.rw += p >= FIRST_RW;
        t.altered += p < FIRST_RW && (flags & WRITE);
        t.nontext += p >= FIRST_RO && (flags & EXEC);
        t.phdr += p == 0 && (flags & READ);
        t.entry += p == ENTRY_PAGE && (flags & EXEC);
        unsigned begin = (p - (p >= FIRST_RW)) * PAGE;
        unsigned end = p < FIRST_RO ? 167620977u :
                       p < FIRST_RW ? 263582096u : DIRECTORY;
        if (begin >= end) {
            t.zero++;
            continue;
        }
        if (end > begin + PAGE) end = begin + PAGE;
        t.partial += end - begin < PAGE;
        t.seam += (MEMBER + begin) / BLOCK != (MEMBER + end - 1) / BLOCK;
        include(blocks, begin, end);
    }
    for (unsigned i = 0; i < BLOCKS; i++) t.blocks += blocks[i];
    include(blocks, 0, 64);
    include(blocks, DIRECTORY, DIRECTORY + DIRECTORY_LEN);
    for (unsigned i = 0; i < BLOCKS; i++) {
        if (!blocks[i]) continue;
        t.directory_blocks++;
        t.runs += !i || !blocks[i - 1];
    }
    // All blocks touched by this particular member are full and unaligned
    // to sectors. Every contiguous run shares its internal sector edges.
    t.sectors = TABLE_SECTORS + t.directory_blocks * (BLOCK / 512) + t.runs;
    return t;
}

static void publish(bool presented, bool at_exit)
{
    if (finished) return;
    finished = true;
    const uint64_t *code = qemu_plugin_scoreboard_find(fetches, 0);
    if (!code) return;
    struct totals t = summarize(code);
    fprintf(result,
        "{\n  \"suite\": \"telegram-virtual-window-v1\",\n"
        "  \"presented\": %u, \"matched_launch\": %u, \"at_exit\": %u, \"invalid\": %u,\n"
        "  \"early_user_translations\": %" PRIu64 ",\n"
        "  \"pages\": %u, \"read\": %u, \"written\": %u, \"executed\": %u,\n"
        "  \"in_text\": %u, \"in_readonly\": %u, \"in_writable\": %u,\n"
        "  \"zero_pages\": %u, \"partial_pages\": %u, \"cross_block_pages\": %u,\n"
        "  \"writes_outside_data\": %u, \"execution_outside_text\": %u,\n"
        "  \"header_read\": %u, \"entry_page_executed\": %u,\n"
        "  \"payload_blocks\": %u, \"including_directory_blocks\": %u,\n"
        "  \"directory_and_payload_runs\": %u, \"unique_sector_bytes_with_table\": %u\n}\n",
        (unsigned)presented, (unsigned)started, (unsigned)at_exit,
        (unsigned)invalid, before_start, t.any, t.read, t.written,
        t.executed, t.text, t.ro, t.rw, t.zero, t.partial, t.seam, t.altered,
        t.nontext, t.phdr, t.entry, t.blocks, t.directory_blocks, t.runs,
        t.sectors * 512u);
    fflush(result);
}

#define PREFIX(s, p) (strncmp((s), (p), sizeof(p) - 1) == 0)

static void poll_serial(bool at_exit)
{
    if (finished) return;
    if (!serial) serial = fopen(serial_path, "r");
    if (!serial) return;
    clearerr(serial);
    char line[2048];
    while (!finished) {
        long start = ftell(serial);
        if (start < 0) { invalid = true; return; }
        if (!fgets(line, sizeof line, serial)) {
            if (ferror(serial)) invalid = true;
            return;
        }
        if (!strchr(line, '\n')) {
            int c;
            do { c = fgetc(serial); } while (c != '\n' && c != EOF);
            if (c == EOF) {
                if (fseek(serial, start, SEEK_SET)) invalid = true;
                return;
            }
            continue;
        }
        if (PREFIX(line, "linux: Telegram desktop table pinned bytes=354961776 ")) pinned = true;
        if (pinned && PREFIX(line, "linux: ORBIMG programs=4 libraries=384 source_files=0")) inventory = true;
        if (inventory && PREFIX(line, "linux: verified profile=telegram ")) verified = true;
        if (verified && PREFIX(line, "linux: Telegram mapped private root sdk=0 network=offline ")) started = true;
        if (started && PREFIX(line, "linux: Wayland view presented ")) publish(true, at_exit);
    }
}

// A memory event is issued by an instruction in the high user window.
// Interpret its width, including instructions that touch two pages.
static void note(uint64_t addr, unsigned width, unsigned access)
{
    if (!width || width > PAGE) { invalid = true; return; }
    if (addr < BASE) {
        uint64_t before = BASE - addr;
        if (before >= width) return;
        width -= (unsigned)before;
        addr = BASE;
    }
    uint64_t offset = addr - BASE;
    if (offset >= LENGTH) return;
    unsigned first = (unsigned)(offset / PAGE);
    unsigned last = (unsigned)((offset + width - 1) / PAGE);
    touched[first] |= access;
    if (last != first && last < PAGES) touched[last] |= access;
}

static void memory(unsigned vcpu, qemu_plugin_meminfo_t info, uint64_t addr, void *data)
{
    (void)vcpu;
    (void)data;
    if (finished || addr - (BASE - PAGE) >= LENGTH + PAGE) return;
    unsigned shift = qemu_plugin_mem_size_shift(info);
    if (shift > 12) { invalid = true; return; }
    note(addr, 1u << shift, qemu_plugin_mem_is_store(info) ? WRITE : READ);
}

// Mark only the first instruction in each distinct page of this TB.
// A branch or fault before reaching another page does not count that page.
static void mark(struct qemu_plugin_insn *insn, unsigned page)
{
    qemu_plugin_u64 flag = {fetches, page * sizeof(uint64_t)};
    qemu_plugin_register_vcpu_insn_exec_inline_per_vcpu(
        insn, QEMU_PLUGIN_INLINE_STORE_U64, flag, 1);
}

static void translate(qemu_plugin_id_t id, struct qemu_plugin_tb *tb)
{
    (void)id;
    if (finished) return;
    uint64_t pc = qemu_plugin_tb_vaddr(tb);
    bool user = pc >= WINDOW_LO && pc < WINDOW_HI;
    if ((!started && user) || (started && !(++translations % 32))) poll_serial(false);
    if (finished || !user) return;
    if (!started) { before_start++; return; }
    size_t count = qemu_plugin_tb_n_insns(tb);
    unsigned previous = PAGES;
    for (size_t i = 0; i < count; i++) {
        struct qemu_plugin_insn *insn = qemu_plugin_tb_get_insn(tb, i);
        qemu_plugin_register_vcpu_mem_cb(insn, memory, QEMU_PLUGIN_CB_NO_REGS,
                                         QEMU_PLUGIN_MEM_RW, NULL);
        uint64_t offset = qemu_plugin_insn_vaddr(insn) - BASE;
        if (offset >= LENGTH) continue;
        size_t bytes = qemu_plugin_insn_size(insn);
        if (!bytes || bytes > 15) { invalid = true; continue; }
        unsigned first = (unsigned)(offset / PAGE);
        unsigned last = (unsigned)((offset + bytes - 1) / PAGE);
        if (first != previous) mark(insn, first);
        if (last != first && last < PAGES) mark(insn, last);
        previous = last;
    }
}

static void finish(qemu_plugin_id_t id, void *opaque)
{
    (void)id;
    (void)opaque;
    poll_serial(true);
    if (!finished) publish(false, true);
    if (serial) fclose(serial);
    fclose(result);
    qemu_plugin_scoreboard_free(fetches);
}

QEMU_PLUGIN_EXPORT int qemu_plugin_install(qemu_plugin_id_t id, const qemu_info_t *info,
                                          int argc, char **argv)
{
    (void)argv;
    if (argc || !info->system_emulation || info->system.smp_vcpus != 1 ||
        info->system.max_vcpus != 1 || strcmp(info->target_name, "x86_64")) return -1;
    serial_path = getenv("ORBITA_OBSERVE_LOG");
    const char *out = getenv("ORBITA_OBSERVE_RESULT");
    if (!serial_path || !out || !strcmp(serial_path, out)) return -1;
    result = fopen(out, "wx");
    if (!result) return -1;
    fetches = qemu_plugin_scoreboard_new(PAGES * sizeof(uint64_t));
    if (!fetches) { fclose(result); return -1; }
    qemu_plugin_register_vcpu_tb_trans_cb(id, translate);
    qemu_plugin_register_atexit_cb(id, finish, NULL);
    return 0;
}
