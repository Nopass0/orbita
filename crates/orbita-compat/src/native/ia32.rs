//! User-mode PE32 import stubs. The CPU executes both sides of the
//! unprivileged mode switch. Only SYSCALL can enter the kernel.
use super::{Error, Program, Result, WinCall};
use alloc::vec::Vec;

pub(super) const GATES: u64 = 32 << 20;
pub(super) const STACK: u64 = 40 << 20;
pub(super) const STRIDE: u64 = 32;
pub(super) const RETURN: u64 = 14;

impl crate::Task {
    /// A PE32 snapshot with its original low addresses. Opening a dialog
    /// still requires the separate, explicit user-approved window binding.
    pub fn native_ia32(&self) -> Option<Result<Program<'_>>> {
        if !self.source.starts_with(b"MZ")
            || !matches!(
                object::FileKind::parse(&**self.source),
                Ok(object::FileKind::Pe32)
            )
        {
            return None;
        }
        Some(Program::profile_for(
            &self.source,
            self.window.is_some(),
            true,
        ))
    }
}

impl Program<'_> {
    /// Patch only a checked, file-backed, non-executable IAT entry. Never
    /// change the source snapshot or install a pointer into the kernel.
    pub(super) fn import32(&mut self, slot: u64) -> Result<()> {
        let target = GATES + self.imports.len() as u64 * STRIDE;
        if slot % 4 != 0 || target + STRIDE > GATES + super::PAGE {
            return Err(Error::Layout);
        }
        let region = self
            .regions
            .iter_mut()
            .find(|r| {
                r.rights & 4 == 0
                    && slot >= r.address
                    && slot + 4 <= r.address + r.data.len() as u64
            })
            .ok_or(Error::Layout)?;
        let offset = (slot - region.address) as usize;
        region.data.to_mut()[offset..offset + 4].copy_from_slice(&(target as u32).to_le_bytes());
        Ok(())
    }
}

pub(super) fn gates(imports: &[WinCall]) -> Vec<u8> {
    let extra = super::win64::random_slot(imports, true) == Some(imports.len());
    let calls = imports
        .iter()
        .copied()
        .chain(extra.then_some(WinCall::SystemRandom));
    let count = imports.len() + usize::from(extra);
    let mut bytes = alloc::vec![0xcc; count * STRIDE as usize];
    for (index, (slot, call)) in bytes
        .chunks_exact_mut(STRIDE as usize)
        .zip(calls)
        .enumerate()
    {
        let address = GATES + STRIDE * index as u64;
        // IA-32 far jump within ring 3 to the flat user code64 selector.
        // Neither the application's return address nor ESP changes.
        slot[0] = 0xea;
        slot[1..5].copy_from_slice(&((address + 7) as u32).to_le_bytes());
        slot[5..7].copy_from_slice(&0x2bu16.to_le_bytes());
        slot[7] = 0xb8; // mov eax, ordinal
        slot[8..12].copy_from_slice(&(index as u32).to_le_bytes());
        slot[12..14].copy_from_slice(&[0x0f, 0x05]); // syscall
        // The kernel checks RIP and ordinal, then IRETQs directly back to
        // this IA-32 RET. stdcall cleans its arguments, cdecl cleans none.
        slot[14] = 0xc2;
        slot[15..17].copy_from_slice(&(call.api().x86_cleanup() as u16).to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Task,
        native::{Action, Console, Host, LOW, STACK_SIZE, WinHeap},
    };
    const HELLO: &[u8] = include_bytes!("../../tests/examples/hello32.exe");
    const WINDOW: &[u8] = include_bytes!("../../tests/examples/window32.exe");
    const READER: &[u8] = include_bytes!("../../tests/examples/reader32.exe");

    #[test]
    fn only_a_reviewed_pe32_has_low_import_addresses_and_32_bit_returns() {
        let task = Task::new("app", HELLO.to_vec(), &[]).unwrap();
        let image = task.native_ia32().unwrap().unwrap();
        assert!(image.ia32());
        assert_eq!(image.entry(), 0x401000);
        assert_eq!(
            image.imports(),
            &[WinCall::Exit, WinCall::Handle, WinCall::Write]
        );
        assert_eq!(image.gate_base(), GATES);
        assert_eq!(image.gate_return(u64::MAX), None);
        assert_eq!(image.gate_return(3), None);
        let gates = image.gates();
        let original = crate::image::Plan::read(HELLO).unwrap();
        for (i, ((slot, _), n)) in original.imports.iter().zip([4u16, 4, 20]).enumerate() {
            let code = &gates[i * STRIDE as usize..][..STRIDE as usize];
            let addr = GATES + i as u64 * STRIDE;
            let data = image
                .regions()
                .iter()
                .find(|r| r.address() <= *slot && *slot < r.address() + r.length())
                .unwrap();
            let start = (*slot - data.address()) as usize;
            assert_eq!(data.rights() & 4, 0);
            assert_eq!(&data.data()[start..start + 4], &(addr as u32).to_le_bytes());
            assert_eq!(code[0], 0xea);
            assert_eq!(&code[1..5], &((addr + 7) as u32).to_le_bytes());
            assert_eq!(&code[5..8], &[0x2b, 0, 0xb8]);
            assert_eq!(&code[8..12], &(i as u32).to_le_bytes());
            assert_eq!(&code[12..15], &[15, 5, 0xc2]);
            assert_eq!(image.gate_return(i as u64), Some(addr + 14));
            assert_eq!(&code[15..17], &n.to_le_bytes());
            assert!(code[17..].iter().all(|b| *b == 0xcc));
        }
        assert_eq!(task.source.as_slice(), HELLO);
        assert!(Program::parse(HELLO).is_err());
        let x64 = Task::new(
            "test32.exe",
            include_bytes!("../../tests/examples/hello.exe").to_vec(),
            &[],
        )
        .unwrap();
        assert!(x64.native_ia32().is_none());
    }

    #[test]
    fn low_mappings_protect_stack_and_code_and_exclude_gates_from_copy_operations() {
        let task = Task::new("reader.exe", READER.to_vec(), &[]).unwrap();
        let mut p = task.native_ia32().unwrap().unwrap();
        let mut map = p.address_space();
        assert!(map.allows(STACK, STACK_SIZE as usize, true));
        assert!(!map.allows(GATES, 1, false));
        assert!(!map.allows(p.entry(), 1, true));
        assert!(!map.seal(STACK, super::super::PAGE));
        assert!(p.import32(p.entry()).is_err());
        assert!(p.import32(0x402001).is_err());
        let stack = p.stack(b"reader.exe\0", b"", 0, 0, None).unwrap();
        assert_eq!(
            stack.pointer() + stack.data().len() as u64,
            STACK + STACK_SIZE
        );
        let mut heap = WinHeap::for_program(&p);
        assert_eq!(heap.allocate(16, |_, _| true), Some(64 << 20));
        assert_eq!(heap.allocate(96 << 20, |_, _| panic!()), None);
        let t = Task::new("window.exe", WINDOW.to_vec(), &[]).unwrap();
        assert!(matches!(t.native_ia32(), Some(Err(Error::WindowRequired))));
        let t = t.with_window().unwrap();
        assert!(
            t.native_ia32()
                .unwrap()
                .unwrap()
                .imports()
                .contains(&WinCall::Message)
        );
    }

    #[test]
    fn image_cannot_overwrite_low_guard_gate_or_stack_pages() {
        for base in [0x10000u32, GATES as u32, STACK as u32, 0x80000000] {
            let mut input = HELLO.to_vec();
            let nt = u32::from_le_bytes(input[60..64].try_into().unwrap()) as usize;
            let field = nt + 24 + 28;
            input[field..field + 4].copy_from_slice(&base.to_le_bytes());
            let task = Task::new("a", input, &[]).unwrap();
            assert!(task.native_ia32().unwrap().is_err());
        }
    }

    struct Ram([u8; 256]);
    impl Host for Ram {
        fn read(&self, address: u64, len: usize) -> Option<&[u8]> {
            self.0.get(address.checked_sub(LOW)? as usize..)?.get(..len)
        }
        fn write(&mut self, address: u64, bytes: &[u8]) -> bool {
            let Some(dest) = address
                .checked_sub(LOW)
                .and_then(|a| self.0.get_mut(a as usize..))
                .and_then(|d| d.get_mut(..bytes.len()))
            else {
                return false;
            };
            dest.copy_from_slice(bytes);
            true
        }
        fn nanos(&self) -> u64 {
            0
        }
        fn unix(&self) -> Option<u64> {
            None
        }
        fn random(&mut self, _: &mut [u8]) -> bool {
            false
        }
    }

    #[test]
    fn stopped_win32_reads_the_callers_four_byte_words_and_fifth_argument() {
        let task = Task::new("app", HELLO.to_vec(), &[]).unwrap();
        let image = task.native_ia32().unwrap().unwrap();
        let stack = image.stack(b"app\0", b"", 0, 0, None).unwrap();
        let mut ram = Ram([0; 256]);
        let mut c = Console::new(&image, 9, 0, 0);
        c.bind_windows(&stack, Some(&task)).unwrap();
        let pc = |n| image.gate_return(n).unwrap();
        ram.0[4..8].copy_from_slice(&(-11i32).to_le_bytes());
        assert_eq!(
            c.windows(&mut ram, 1, pc(1) + 1, LOW, [0; 4]),
            Action::Exit(126)
        );
        assert_eq!(
            c.windows(&mut ram, 1, pc(0), LOW, [0; 4]),
            Action::Exit(126)
        );
        let Action::Resume(handle) = c.windows(&mut ram, 1, pc(1), LOW, [0; 4]) else {
            panic!()
        };
        for (slot, value) in ram.0[4..]
            .chunks_exact_mut(4)
            .zip([handle, LOW + 32, 3, LOW + 48, 0])
        {
            slot.copy_from_slice(&(value as u32).to_le_bytes());
        }
        ram.0[32..35].copy_from_slice(b"ok!");
        assert_eq!(
            c.windows(&mut ram, 2, pc(2), LOW, [u64::MAX; 4]),
            Action::Resume(1)
        );
        assert_eq!(&ram.0[48..52], &3u32.to_le_bytes());
        ram.0[4..8].copy_from_slice(&27u32.to_le_bytes());
        assert_eq!(c.windows(&mut ram, 0, pc(0), LOW, [0; 4]), Action::Exit(27));
        assert_eq!(c.finish_reviewed(27).unwrap().stdout, "ok!");
    }
}
