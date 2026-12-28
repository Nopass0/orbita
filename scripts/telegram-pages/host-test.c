// Host callback contract test. Does not start QEMU or execute a guest.
#include "page-window.c"
#include <assert.h>
struct qemu_plugin_scoreboard { uint64_t values[PAGES]; };
struct qemu_plugin_insn { uint64_t at; size_t size; qemu_plugin_vcpu_mem_cb_t mem; };
struct qemu_plugin_tb { struct qemu_plugin_insn insns[2]; };
static qemu_plugin_vcpu_tb_trans_cb_t trans;
static qemu_plugin_udata_cb_t leave;
static unsigned marks;
struct qemu_plugin_scoreboard *qemu_plugin_scoreboard_new(size_t n)
{
    assert(n == PAGES * sizeof(uint64_t));
    return calloc(1, sizeof(struct qemu_plugin_scoreboard));
}
void *qemu_plugin_scoreboard_find(struct qemu_plugin_scoreboard *s, unsigned c)
{
    assert(!c); return s->values;
}
void qemu_plugin_scoreboard_free(struct qemu_plugin_scoreboard *s) { free(s); }
void qemu_plugin_register_atexit_cb(qemu_plugin_id_t id, qemu_plugin_udata_cb_t f, void *u)
{
    assert(id == 1 && !u); leave = f;
}
void qemu_plugin_register_vcpu_tb_trans_cb(qemu_plugin_id_t id, qemu_plugin_vcpu_tb_trans_cb_t f)
{
    assert(id == 1); trans = f;
}
size_t qemu_plugin_tb_n_insns(const struct qemu_plugin_tb *tb) { assert(tb);return 2; }
uint64_t qemu_plugin_tb_vaddr(const struct qemu_plugin_tb *tb) { return tb->insns[0].at; }
struct qemu_plugin_insn *qemu_plugin_tb_get_insn(const struct qemu_plugin_tb *tb, size_t n)
{
    assert(n < 2);return (struct qemu_plugin_insn *)&tb->insns[n];
}
uint64_t qemu_plugin_insn_vaddr(const struct qemu_plugin_insn *i) { return i->at; }
size_t qemu_plugin_insn_size(const struct qemu_plugin_insn *i) { return i->size; }
unsigned qemu_plugin_mem_size_shift(qemu_plugin_meminfo_t info) {return info & 15u;}
bool qemu_plugin_mem_is_store(qemu_plugin_meminfo_t info) {return !!(info & 16u);}
void qemu_plugin_register_vcpu_mem_cb(struct qemu_plugin_insn *i, qemu_plugin_vcpu_mem_cb_t cb,
    enum qemu_plugin_cb_flags flags, enum qemu_plugin_mem_rw rw, void *arg)
{
    assert(flags == QEMU_PLUGIN_CB_NO_REGS && rw == QEMU_PLUGIN_MEM_RW && !arg);
    i->mem = cb;
}
void qemu_plugin_register_vcpu_insn_exec_inline_per_vcpu(
    struct qemu_plugin_insn *i, enum qemu_plugin_op op, qemu_plugin_u64 flag, uint64_t v)
{
    assert(i && op == QEMU_PLUGIN_INLINE_STORE_U64 && v == 1 && flag.score == fetches);
    assert(flag.offset < PAGES * sizeof(uint64_t) && !(flag.offset % sizeof(uint64_t)));
    fetches->values[flag.offset / sizeof(uint64_t)] = v;
    marks++;
}

int main(void)
{
    qemu_info_t info = {.system_emulation = 1, .target_name="x86_64", .system={1,2}};
    assert(qemu_plugin_install(1,&info,0,NULL) != 0);
    info.system.max_vcpus=1;
    assert(qemu_plugin_install(1,&info,1,NULL) != 0);
    info.system_emulation=false;
    assert(qemu_plugin_install(1,&info,0,NULL) != 0);
    info.system_emulation=true;
    assert(qemu_plugin_install(1,&info,0,NULL) == 0);
    assert(fetches && trans && leave && !started && !finished);

    for (unsigned p = 0; p < PAGES; p++) {
        touched[p] = READ | (p>=FIRST_RW ? WRITE : 0);
        fetches->values[p] = p<FIRST_RO;
    }
    struct totals t = summarize(fetches->values);
    assert(t.any == 67792 && t.read == 67792 && t.written == 3440 && t.executed == 40924);
    assert(t.ro == 23428 && t.text == 40924 && t.rw == 3440 && !t.nontext && !t.altered);
    assert(t.zero == 1472 && t.partial == 3 && t.seam == 1036);
    assert(t.blocks == 1037 && t.directory_blocks == 1037 && t.runs == 1);
    assert(t.sectors * 512u == 271887360 && t.entry && t.phdr);
    memset(touched, 0, sizeof touched);
    memset(fetches->values, 0, sizeof fetches->values);

    note(BASE-PAGE,PAGE,READ);
    note(BASE+LENGTH,1,WRITE);
    note(UINT64_MAX,8,READ);
    assert(summarize(fetches->values).any == 0);
    note(BASE-1,2,READ);
    note(BASE+PAGE-1,2,WRITE);
    note(BASE+LENGTH-1,4,READ);
    t=summarize(fetches->values);
    assert(t.any == 3 && t.read == 2 && t.written == 2 && t.altered == 2);
    memset(touched,0,sizeof touched);

    FILE *f = fopen(serial_path, "wx");
    assert(f);
    fputs("linux: Wayland view presented 1\n",f);
    fputs("log: linux: Telegram desktop table pinned bytes=354961776 \n",f);
    fputs("linux: Telegram mapped private root sdk=0 network=offline \n",f);
    fflush(f);
    poll_serial(false);
    assert(!finished && !started);
    fputs("linux: Telegram desktop table pinned bytes=354961776 time\n",f);
    fputs("linux: ORBIMG programs=4 libraries=384 source_files=0\r\n",f);
    fputs("linux: verified profile=telegram files=1019\n",f);
    fputs("linux: Telegram mapped private root sdk=0 network=offline ",f);
    fflush(f);
    poll_serial(false);
    assert(!started);
    fputs("timing\n",f);
    fflush(f);
    uint64_t pc=BASE+PAGE*(ENTRY_PAGE+1)-1;
    struct qemu_plugin_tb tb={.insns={{pc,3,NULL},{pc+3,1,NULL}}};
    trans(1,&tb);
    assert(started && !finished && !invalid && !before_start && marks==2);
    tb.insns[0].mem(0,3,BASE+64,NULL);
    tb.insns[1].mem(0,16+3,BASE+FIRST_RW*PAGE,NULL);
    tb.insns[0].mem(0,0,UINT64_MAX,NULL);
    assert(summarize(fetches->values).any==4);
    fputs("linux: Wayland view presented 720x504",f);
    fflush(f);
    poll_serial(false);
    assert(!finished);
    fputs("\n",f);
    fclose(f);
    poll_serial(false);
    assert(finished && !invalid);
    tb.insns[0].mem(0,3,BASE+PAGE,NULL);
    assert(summarize(fetches->values).any==4);
    leave(1,NULL);
    puts("HOST_ONLY callback boundaries, serial gating, all 67792 page recipes and block counts verified");
}
