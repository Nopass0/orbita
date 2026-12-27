/* SPDX-License-Identifier: MIT
   Orbita v4 library reader for the x86-64 dynamic linker.
   The records returned here are the application's dl_iterate_phdr ABI.
   They live outside the mapped module. No source file header is built. */
#ifndef ORBITA_MODULE_H
#define ORBITA_MODULE_H
#include <elf.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <string.h>

enum { ORB_HEADER = 64, ORB_RECORD = 28, ORB_LIMIT = 24 };
struct orbita_module
{
  uint32_t entry, count;
  Elf64_Phdr records[ORB_LIMIT];
};

static inline uint32_t
orb_word (const unsigned char *p)
{
  return (uint32_t) p[0] | (uint32_t) p[1] << 8
    | (uint32_t) p[2] << 16 | (uint32_t) p[3] << 24;
}

static bool
orbita_decode (const void *bytes, size_t available, uint64_t size,
               struct orbita_module *module)
{
  static const uint32_t types[] = {
    PT_NULL, PT_LOAD, PT_DYNAMIC, PT_TLS, PT_GNU_EH_FRAME, PT_GNU_RELRO,
    PT_GNU_STACK, PT_NOTE, PT_GNU_PROPERTY, PT_INTERP
  };
  const unsigned char *h = bytes;
  const uint32_t limit = 0x80000000u;
  if (available < ORB_HEADER || size > limit || available > size
      || memcmp (h, "ORBIMG\004\001", 8) || orb_word (h + 12) != size)
    return false;
  uint32_t count = orb_word (h + 16), entry = orb_word (h + 8);
  if (!count || count > ORB_LIMIT || orb_word (h + 20) != ORB_HEADER + count * ORB_RECORD
      || ORB_HEADER + count * ORB_RECORD > available)
    return false;
  for (size_t i = 24; i < ORB_HEADER; ++i)
    if (h[i])
      return false;

  uint32_t end = 0, seen = 0;
  bool code = false, start = entry == 0;
  for (uint32_t i = 0; i < count; ++i)
    {
      const unsigned char *p = h + ORB_HEADER + ORB_RECORD * i;
      uint32_t tag = orb_word (p), flags = orb_word (p + 4);
      uint32_t off = orb_word (p + 8), addr = orb_word (p + 12);
      uint32_t n = orb_word (p + 16), total = orb_word (p + 20), align = orb_word (p + 24);
      if (!tag || tag >= sizeof types / sizeof types[0]
          || (flags != 1 && flags != 3 && flags != 5)
          || (align & (align - 1)) || align > 2097152
          || n > total || off > size || n > size - off
          || addr >= limit || total > limit - addr)
        return false;
      uint32_t kind = types[tag];
      if (kind != PT_LOAD && kind != PT_NOTE)
        {
          if (seen & (1u << tag))
            return false;
          seen |= 1u << tag;
        }
      if (kind == PT_LOAD)
        {
          uint32_t page = align < 4096 ? 4096 : align;
          if (!total || addr < end || ((off ^ addr) & (page - 1)))
            return false;
          if (!end && (addr || off || flags != 1 || n < ORB_HEADER + count * ORB_RECORD))
            return false;
          end = (addr + total + 4095u) & ~4095u;
          if (flags == 5 && n)
            {
              code = true;
              start |= addr <= entry && entry < addr + n;
            }
        }
      else if ((kind == PT_GNU_STACK && (flags != 3 || n || total))
               || (kind == PT_DYNAMIC && (!n || n % 16 || total != n))
               || (kind == PT_TLS && !align))
        return false;
      module->records[i] = (Elf64_Phdr) {
        .p_type = kind, .p_flags = PF_R | ((flags & 2) ? PF_W : 0)
                                    | ((flags & 4) ? PF_X : 0),
        .p_offset = off, .p_vaddr = addr, .p_paddr = addr,
        .p_filesz = n, .p_memsz = total, .p_align = align
      };
    }
  if (!start || !code || !(seen & (1u << 2)))
    return false;

  /* A secondary record must refer to the same bytes via either address. */
  for (uint32_t i = 0; i < count; ++i)
    {
      const Elf64_Phdr *r = module->records + i;
      if (r->p_type == PT_LOAD || r->p_type == PT_GNU_STACK)
        continue;
      uint32_t j;
      for (j = 0; j < count; ++j)
        {
          const Elf64_Phdr *m = module->records + j;
          if (m->p_type == PT_LOAD && r->p_offset >= m->p_offset
              && r->p_vaddr >= m->p_vaddr
              && r->p_offset - m->p_offset == r->p_vaddr - m->p_vaddr
              && r->p_offset + r->p_filesz <= m->p_offset + m->p_filesz
              && r->p_vaddr + r->p_memsz <= m->p_vaddr + m->p_memsz)
            break;
        }
      if (j == count)
        return false;
    }
  module->entry = entry;
  module->count = count;
  return true;
}
#endif
