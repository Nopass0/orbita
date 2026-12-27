"""Source adaptation of the pinned glibc link editor for Orbita modules.

No system files are modified. Only the build's private source tree is
accepted. The resulting ld.so is an intermediate artifact for import into
ORBIMG v3. It cannot be used as a host Linux program interpreter.
"""
import hashlib
from pathlib import Path
import shutil

SOURCE = Path(__file__).with_name("fixtures") / "rtld"
DIGESTS = {
    "dl-load.c": "797f693fa4af70f06002ae0a40d166ab000aabd16c788f4e7a9124e1af4b5e27",
    "dl-load.h": "a289ac9938b45393011d4b0a0de8668d1d1c8433d5019e8030f8ac417178b11f",
    "rtld.c": "e6f5a773bff5eb4d2312ce456992d8d3db849dcc4761adfe210e0fbcdc226b6f",
}


def span(text, begin, end, replacement):
    """Replace one known source region, retaining the end marker."""
    if text.count(begin) != 1:
        raise ValueError(f"ambiguous glibc source marker {begin!r}")
    start = text.index(begin)
    return text[:start] + replacement + text[text.index(end, start + len(begin)):]


def adapt_load(text):
    """The dynamic linker keeps relocations, versioning, TLS and constructors."""
    text = span(text, "/* Type for the buffer we put", '#include "dynamic-link.h"', '''
#include "orbita-module.h"
struct filebuf
{
  struct orbita_module module;
};

''')
    text = text.replace("  const ElfW(Ehdr) *header;\n", "")
    text = span(text, "  /* This is the ELF header.", "  /* Enter the new object", "")
    text = span(text, "  /* Extract the remaining details", "   /* On most platforms", '''
  l->l_entry = fbp->module.entry;
  type = ET_DYN;
  l->l_phnum = fbp->module.count;
  phdr = fbp->module.records;

''')
    text = text.replace("_dl_map_segments (l, fd, header, type,",
                        "_dl_map_segments (l, fd, NULL, type,")
    text = text.replace("header->e_phnum", "l->l_phnum")
    text = span(text, "/* Open a file and verify it is an ELF file", "   If FD is not -1,",
                "/* Only bounded Orbita shared modules can be linked.\n\n")
    text = span(text, "  /* This is the expected ELF header.", "#ifdef SHARED", "")
    text = span(text, "      ElfW(Ehdr) *ehdr;", "\n    }\n\n  return fd;", '''
      unsigned char buf[ORB_HEADER + ORB_RECORD * ORB_LIMIT];
      struct __stat64_t64 st;
      size_t used = 0;
      int error = 0;
      if (__fstat64_time64 (fd, &st) != 0)
        error = errno;
      else
        while (used < sizeof buf)
          {
            ssize_t n = __read_nocancel (fd, buf + used, sizeof buf - used);
            if (n <= 0)
              {
                if (n < 0)
                  error = errno;
                break;
              }
            used += n;
          }
      if (error || !orbita_decode (buf, used, st.st_size, &fbp->module))
        {
          struct dl_exception exception;
          _dl_exception_create (&exception, name, "invalid ORBIMG library");
          if (free_name)
            free ((char *) name);
          __close_nocancel (fd);
          _dl_signal_exception (error, &exception, NULL);
        }''')
    text = text.replace("ELFW(CLASS) == ELFCLASS32", "__WORDSIZE == 32")
    if any(key in text for key in ("header->e_", "ehdr->", "fbp->buf", "VALID_ELF_HEADER (")):
        raise ValueError("unconverted source file header")
    return text


def adapt_self(text):
    """The editor itself receives an ORBIMG v3 mapping from the kernel."""
    text = span(text, "  /* Starting from binutils-2.23,", "  _dl_rtld_map.l_contiguous = 1;", r'''
  const unsigned char *h = (const unsigned char *) _dl_rtld_map.l_map_start;
  uint32_t offset, count;
  memcpy (&offset, h + 16, sizeof offset);
  memcpy (&count, h + 20, sizeof count);
  if (memcmp (h, "ORBIMG\003\001", 8) || offset != 64 || !count || count > 512)
    _dl_fatal_printf ("invalid Orbita link editor image\n");
  const ElfW(Phdr) *rtld_phdr = (const void *) (h + offset);
  _dl_rtld_map.l_phdr = rtld_phdr;
  _dl_rtld_map.l_phnum = count;

''')
    return text.replace("rtld_ehdr->e_phnum", "count")


def adapt(tree):
    directory = Path(tree) / "elf"
    files = {}
    for filename, pin in DIGESTS.items():
        raw = (directory / filename).read_bytes()
        if hashlib.sha256(raw).hexdigest() != pin:
            raise ValueError(f"unexpected glibc revision for {filename}")
        files[filename] = raw.decode("utf-8")
    files["dl-load.c"] = adapt_load(files["dl-load.c"])
    # The compact module table is never mapped as glibc program headers.
    # A null header asks the existing allocation path to retain a private
    # typed copy, with the usual lifetime and _dl_close cleanup.
    files["dl-load.h"] = files["dl-load.h"].replace(
        "if (l->l_phdr == NULL", "if (header != NULL && l->l_phdr == NULL")
    files["rtld.c"] = adapt_self(files["rtld.c"])
    for filename, text in files.items():
        (directory / filename).write_text(text, encoding="utf-8")
    shutil.copyfile(SOURCE / "orbita-module.h", directory / "orbita-module.h")
