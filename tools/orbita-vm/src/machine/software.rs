//! Software x86-64. Only the active mailbox crosses the CPU library's
//! memory API. Reuse backing storage across frames and sector requests.
use super::*;

struct State {
    devices: Devices,
    buffer: Vec<u8>,
    error: Option<String>,
}

fn output(cpu: &mut Unicorn<State>, port: u16, size: usize, value: u32) -> Result<(), Error> {
    if size == 4 && port == composite::SUBMIT_PORT {
        let mut list = [0; composite::HEADER * 4];
        cpu.mem_read(composite::LIST as u64, &mut list)?;
        let size = cpu.get_data().devices.display_size();
        let header = composite::Header::decode(&list, size);
        let mut arena = std::mem::take(&mut cpu.get_data_mut().buffer);
        let mut packet = if let Some(h) = header
            && value == composite::VERSION
        {
            let n = h.list_size();
            cpu.mem_read(composite::LIST as u64, &mut arena[..n])?;
            draw::Packet::decode(&arena[..n], size)
        } else {
            None
        };
        if let Some(p) = packet.as_mut() {
            p.gather(&mut arena, |address, out| cpu.mem_read(address as u64, out))?;
        }
        let result = cpu.get_data_mut().devices.compose(packet, &arena);
        cpu.get_data_mut().buffer = arena;
        return result;
    }
    let (w, h) = cpu.get_data().devices.gpu.size();
    let len = w * h * 4;
    let mut low = std::mem::take(&mut cpu.get_data_mut().buffer);
    if size == 4 {
        if port == NET_TX {
            if let Some(range) = net::tx_range(value) {
                cpu.mem_read(NET_TX_BUFFER, &mut low[range])?;
            }
        } else if port == WRITE {
            cpu.mem_read(BOUNCE, &mut low[BOUNCE as usize..BOUNCE as usize + 512])?;
        } else if matches!(port, PRESENT | TRIANGLE) && value == 1 {
            let result = result_frame(w, h);
            let required = result as usize + len;
            if low.len() < required {
                low.resize(required, 0);
            }
            cpu.mem_read(FRAME, &mut low[FRAME as usize..FRAME as usize + len])?;
            if port == TRIANGLE {
                cpu.mem_read(
                    VERTICES,
                    &mut low[VERTICES as usize..VERTICES as usize + 36],
                )?;
            }
        }
    }
    cpu.get_data_mut()
        .devices
        .output(port, size, value, &mut low)?;
    if size == 4 {
        if port == NET_RX {
            let range = cpu.get_data().devices.net.received();
            if !range.is_empty() {
                cpu.mem_write(NET_RX_BUFFER, &low[range])?;
            }
        } else if port == READ && cpu.get_data().devices.status {
            cpu.mem_write(BOUNCE, &low[BOUNCE as usize..BOUNCE as usize + 512])?;
        } else if port == TRIANGLE && value == 1 {
            let result = result_frame(w, h);
            cpu.mem_write(result, &low[result as usize..result as usize + len])?;
        }
    }
    cpu.get_data_mut().buffer = low;
    if cpu.get_data().devices.exited {
        cpu.emu_stop()?;
    }
    Ok(())
}

pub(super) fn run(image: &Image, devices: Devices) -> Result<(), Error> {
    let (w, h) = dimensions(devices.display);
    let label = devices.adapter_name();
    let state = State {
        devices,
        buffer: vec![0; RESULT_FRAME as usize + w * h * 4],
        error: None,
    };
    let mut cpu = Unicorn::new_with_data(Arch::X86, Mode::MODE_64, state)?;
    image.install(&mut cpu)?;
    cpu.mem_map(0, RAM_END, Prot::ALL)?;
    cpu.mem_map(RAM_END, 1024 * 1024, Prot::ALL)?;
    cpu.mem_map(0xfee0_0000, 4096, Prot::READ | Prot::WRITE)?;
    cpu.mem_map(0xfec0_0000, 4096, Prot::READ | Prot::WRITE)?;
    cpu.mem_write(ADAPTER_NAME, &label)?;
    let seed = entropy::fresh()?;
    cpu.mem_write(SEED_BUFFER, &*seed)?;
    drop(seed);
    cpu.reg_write(RegisterX86::RSP, STACK_TOP - 40)?;
    cpu.reg_write(RegisterX86::RCX, COOKIE)?;
    cpu.reg_write(RegisterX86::CR4, 0x600)?;
    cpu.add_insn_in_hook(|cpu, port, size| cpu.get_data_mut().devices.input(port as u16, size))?;
    cpu.add_insn_out_hook(|cpu, port, size, value| {
        if let Err(e) = output(cpu, port as u16, size, value) {
            cpu.get_data_mut().error = Some(e.to_string());
            let _ = cpu.emu_stop();
        }
    })?;
    let mut ip = image.entry;
    loop {
        cpu.get_data().devices.check_timeout()?;
        let outcome = cpu.emu_start(ip, 0, 1_000_000, 0);
        if let Some(error) = cpu.get_data_mut().error.take() {
            return Err(error.into());
        }
        if cpu.get_data().devices.exited {
            outcome?;
            return cpu.get_data().devices.done();
        }
        ip = cpu.reg_read(RegisterX86::RIP)?;
        if let Err(e) = outcome {
            return Err(format!("guest stopped at RIP={ip:#x}: {e}").into());
        }
        if cpu.query(unicorn_engine::unicorn_const::Query::TIMEOUT)? == 0 {
            return Err(format!("unexpected guest stop at RIP={ip:#x}").into());
        }
    }
}
