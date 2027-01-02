//! Opt-in integration test for one pinned, signed installed APK on Linux.
//! Run only the verifier's native x86-64 output in a separate executable.
//! No package library, DEX or package data is mapped executable. Replace
//! each exact two-byte Orbita service instruction with a test return to
//! capture the real continuation PC, service number, registers and budget.
extern crate std;
use super::*;
use crate::dex::bootstrap::Bootstrap;
use alloc::{collections::BTreeMap, format, string::String, vec};
use core::{fmt::Write as _, num::NonZeroU64};
use std::{
    env, fs,
    io::{Read, Write},
    process::{Child, Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) struct Worker {
    child: Child,
    entries: BTreeMap<u32, u32>,
    issued: usize,
    last: Option<(usize, usize)>,
    sites: BTreeMap<u32, (usize, usize)>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.child.stdin.take();
        let _ = self.child.wait();
    }
}

fn digest(raw: [u8; 32]) -> String {
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn start(plan: &Bootstrap) -> Result<Worker> {
    if plan.package != "org.telegram.messenger.beta"
        || digest(plan.verified.file_sha256)
            != "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
        || digest(plan.verified.certificate_sha256)
            != "fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44"
        || plan.provider_target()?.is_none()
    {
        return Err(Bad);
    }
    let image = plan.native_image()?;
    let mut code = image.code.clone();
    let mut entries = BTreeMap::new();
    let mut sites = BTreeMap::new();
    let mut table = String::new();
    let mut gate = |next: u32, service: u32| -> Result<()> {
        let end = next as usize;
        let at = end.checked_sub(TRAP_END as usize).ok_or(Bad)?;
        let mut expected = Vec::new();
        emit::gate(&mut expected, service);
        if code.get(at..at + expected.len()) != Some(expected.as_slice()) {
            return Err(Bad);
        }
        // The compiler reserves RBP. CALL *RBP saves exactly the PC just
        // after the replaced instruction and never invokes a host service.
        code[end - 2..end].copy_from_slice(&[0xff, 0xd5]);
        Ok(())
    };
    gate(TRAP_END, 0)?;
    gate(EXHAUSTED + TRAP_END, u32::MAX)?;
    for (method, body) in image.methods.iter().enumerate() {
        for (index, site) in body.iter().enumerate() {
            let ordinal = u32::try_from(entries.len()).map_err(|_| Bad)?;
            if site.start as usize >= image.code.len()
                || entries.insert(site.start, ordinal).is_some()
            {
                return Err(Bad);
            }
            writeln!(table, ".quad image+{}", site.start).map_err(|_| Bad)?;
            if site.resume != 0 {
                gate(site.resume, u32::try_from(index + 1).map_err(|_| Bad)?)?;
                if sites.insert(site.resume, (method, index)).is_some() {
                    return Err(Bad);
                }
            }
        }
    }
    if entries.is_empty() {
        return Err(Bad);
    }
    let dir = env::temp_dir().join(format!(
        "orbita-provider-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Bad)?
            .as_nanos()
    ));
    fs::create_dir(&dir).map_err(|_| Bad)?;
    let launch = || -> std::io::Result<Child> {
        fs::write(dir.join("verified.bin"), code)?;
        let program = format!(
            r#"
.text
.globl _start
_start:
    mov $37,%eax
    mov $60,%edi
    syscall
read_request:
    xor %eax,%eax
    xor %edi,%edi
    lea request(%rip),%rsi
    mov ${input},%edx
    syscall
    test %rax,%rax
    je done
    cmp ${input},%rax
    jne invalid
    mov request(%rip),%eax
    cmp ${count},%eax
    jae invalid
    lea slots(%rip),%rdi
    mov request+4(%rip),%r8d
    mov $-1,%r9d
    lea service(%rip),%rbp
    jmp *targets(,%rax,8)
service:
    pop %rdx
    lea image(%rip),%rcx
    sub %rcx,%rdx
    mov %rdx,reply(%rip)
    mov %rax,reply+8(%rip)
    mov %r8,reply+16(%rip)
    mov $1,%eax
    mov $1,%edi
    lea reply(%rip),%rsi
    mov ${output},%edx
    syscall
    cmp ${output},%rax
    jne invalid
    jmp read_request
invalid:
    mov $1,%edi
    jmp finish
done:
    xor %edi,%edi
finish:
    mov $60,%eax
    syscall
    ud2
image:
    .incbin "verified.bin"
.section .rodata
.balign 8
targets:
{table}
.section .bss
.balign 8
reply:
    .zero 16
request:
    .zero 8
slots:
    .zero {slots}
.section .note.GNU-stack,"",@progbits
"#,
            input = 8 + 8 * MAX_REGISTERS,
            output = 24 + 8 * MAX_REGISTERS,
            count = entries.len(),
            slots = 8 * MAX_REGISTERS
        );
        fs::write(dir.join("worker.s"), program)?;
        let status = Command::new("cc")
            .current_dir(&dir)
            .args([
                "-static",
                "-nostdlib",
                "-no-pie",
                "-Wl,-z,noexecstack",
                "worker.s",
                "-o",
                "worker",
            ])
            .status()?;
        if !status.success() {
            return Err(std::io::Error::other("worker build failed"));
        }
        Command::new(dir.join("worker"))
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
    };
    let child = launch();
    let _ = fs::remove_dir_all(&dir);
    Ok(Worker {
        child: child.map_err(|_| Bad)?,
        entries,
        sites,
        issued: 0,
        last: None,
    })
}

impl Worker {
    pub(crate) fn position(&self) -> (usize, Option<(usize, usize)>) {
        (self.issued, self.last)
    }
}

// This Linux-only opt-in harness samples elapsed boot time, including
// suspend, from the OS. Do not substitute wall time when it is missing.
fn boot_time_ns(value: &str) -> Option<u64> {
    let (sec, fraction) = value.split_ascii_whitespace().next()?.split_once('.')?;
    if sec.is_empty()
        || !sec.bytes().all(|b| b.is_ascii_digit())
        || !(1..=9).contains(&fraction.len())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    sec.parse::<u64>()
        .ok()?
        .checked_mul(1_000_000_000)?
        .checked_add(fraction.parse::<u64>().ok()? * 10u64.pow(9 - fraction.len() as u32))
}

#[test]
fn signed_host_elapsed_time_keeps_both_words_and_rejects_bad_samples() {
    assert_eq!(
        boot_time_ns("4294967.298 100.21\n"),
        Some(4_294_967_298_000_000)
    );
    assert_eq!(boot_time_ns("12.34 90.12"), Some(12_340_000_000));
    for text in [
        "",
        "-4.00",
        "1.",
        ".0",
        "12",
        "12.0012345678",
        "0.+2",
        "18446744074.00",
    ] {
        assert_eq!(boot_time_ns(text), None);
    }
}

impl Executor for Worker {
    fn available_processors(&self) -> Option<core::num::NonZeroU32> {
        // The child inherits this runner's CPU affinity and cgroup.
        let count = std::thread::available_parallelism().ok()?.get();
        core::num::NonZeroU32::new(u32::try_from(count).ok()?)
    }
    fn clock_ns(&self, source: Clock) -> Option<u64> {
        match source {
            Clock::Elapsed => boot_time_ns(&fs::read_to_string("/proc/uptime").ok()?),
            Clock::Unix => std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_nanos()
                .try_into()
                .ok(),
            Clock::Awake => None,
        }
    }

    fn thread_id(&self) -> Option<NonZeroU64> {
        NonZeroU64::new(u64::from(self.child.id()))
    }
    fn enter(&mut self, entry: Entry, slots: &mut Slots) -> Result<Trap> {
        let target = self.entries.get(&entry.offset).ok_or(Bad)?;
        let mut message = Vec::with_capacity(8 + 8 * MAX_REGISTERS);
        message.extend_from_slice(&target.to_le_bytes());
        message.extend_from_slice(&entry.steps.to_le_bytes());
        for value in slots.iter() {
            message.extend_from_slice(&value.to_le_bytes());
        }
        self.child
            .stdin
            .as_mut()
            .ok_or(Bad)?
            .write_all(&message)
            .map_err(|_| Bad)?;
        let mut reply = vec![0; 24 + 8 * MAX_REGISTERS];
        self.child
            .stdout
            .as_mut()
            .ok_or(Bad)?
            .read_exact(&mut reply)
            .map_err(|_| Bad)?;
        let mut words = reply
            .as_chunks::<8>()
            .0
            .iter()
            .map(|v| u64::from_le_bytes(*v));
        let trap = Trap {
            next: words.next().ok_or(Bad)?,
            service: words.next().ok_or(Bad)?,
            steps: words.next().ok_or(Bad)?,
        };
        let next = u32::try_from(trap.next).map_err(|_| Bad)?;
        self.issued += 1;
        self.last = self.sites.get(&next).copied();
        if next != EXHAUSTED + TRAP_END && next != TRAP_END {
            if !self.last.is_some_and(|(_, i)| trap.service == i as u64 + 1)
                || trap.steps >= u64::from(entry.steps)
            {
                return Err(Bad);
            }
            for (dst, value) in slots.iter_mut().zip(words) {
                *dst = value;
            }
        }
        Ok(trap)
    }
}
