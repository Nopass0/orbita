//! Kernel-side host adapters bridging shell/process contracts to kernel services.

use crate::disk::AhciSectorDisk;
use orbita_fs::diskfs::{OrbitaDiskFs, manual_packages::{ManualPackageStore, PackageName, Removal, MAX_IMAGE_BYTES}};
use orbita_net::{Ipv4Address, NetworkStack, StackEvent};
use orbita_process::{ProcessEngine, ProcessHost};
use orbita_shell::{InstalledPackageInfo, ManualRemoval, ShellRuntime};
use orbita_std::{format, println, String, Vec};

/// The kernel side of the process API: the shell process consumes stdin
/// lines (commands) and answers on stdout. Everything the process can do
/// goes through this trait implementation — it has no other access to
/// kernel structures.
pub(crate) struct ShellProcessHost<'a> {
    #[allow(dead_code)]
    pub(crate) runtime: &'a ShellRuntime,
}

impl ProcessHost for ShellProcessHost<'_> {
    fn on_stdin_line(&mut self, process: &mut orbita_process::Process, line: &str) {
        // Minimal in-process path: echo + command listing come from the
        // ORBEXEC manifest; real execution is bridged by the console loop
        // (see kernel_main) which also owns the MemoryVolume.
        let upper = line.trim();
        if upper == "exit" {
            process.request_exit(orbita_process::ExitStatus::Success);
            return;
        }
        process.fd_table.stdout.push_line(line);
    }
}

/// Adapter exposing kernel services (process execution, process table,
/// networking) to the shell through the [`orbita_shell::ShellHost`] trait.
pub(crate) struct KernelShellHost<'a> {
    pub(crate) background: Option<bool>,
    pub(crate) process_engine: &'a mut Option<ProcessEngine>,
    pub(crate) net_stack: &'a mut NetworkStack,
    pub(crate) live_nic: &'a mut Option<orbita_hw::E1000>,
    pub(crate) system_disk: Option<(&'a mut OrbitaDiskFs, &'a mut AhciSectorDisk)>,
}

impl orbita_shell::ShellHost for KernelShellHost<'_> {
    fn background(&mut self, enabled: bool) -> bool {
        if let Some(flag) = &mut self.background {
            *flag = enabled;
            return true;
        }
        false
    }

    fn jobs(&self) -> String { crate::abi::job_status() }

    fn exec_app(
        &mut self,
        env: &mut orbita_shell::ShellEnvironment,
        fs: &mut orbita_fs::MemoryVolume,
        path: &str,
        args: &[String],
    ) -> Result<(i32, String), String> {
        let bytes = fs
            .read_file_path(path)
            .map_err(|_| format!("run: cannot read {path}"))?;
        let binary = orbita_process::OrbExec::parse(&bytes)
            .map_err(|_| format!("run: {path} is not a valid ORBEXEC binary"))?;
        self.launch(fs, &binary, false, env, args)
    }

    fn manual_packages(&mut self) -> Option<Vec<String>> {
        self.package_store().map(|store| store.names())
    }

    fn manual_info(&mut self, name: PackageName<'_>) -> Result<Option<InstalledPackageInfo>, String> {
        let Some(mut store) = self.package_store() else {
            return Err(String::from("persistent package storage unavailable"));
        };
        let Some(bytes) = store.load(name).map_err(|err| format!("system volume: {err:?}"))?
            else { return Ok(None); };
        let binary = Self::parse_manual(name, &bytes)?;
        Ok(Some(InstalledPackageInfo {
            image_bytes: bytes.len(),
            version: binary.manifest().get("version").cloned(),
            description: binary.manifest().get("description").cloned(),
        }))
    }

    fn install_manual(&mut self, name: PackageName<'_>, bytes: &[u8]) -> Result<(), String> {
        let image = Self::parse_manual(name, bytes)?;
        // Leave the currently installed file intact unless the replacement
        // passes the same bounds checks as the native loader. No load or
        // execution happens as part of the preflight.
        orbita_abi::native_elf::NativeImage::parse(image.payload())
            .map_err(|error| format!("invalid native image ({error:?})"))?;
        self.package_store().ok_or_else(|| String::from("system volume unavailable"))?
            .save(name, bytes).map_err(|err| format!("system volume: {err:?}"))
    }

    fn remove_manual(&mut self, name: PackageName<'_>) -> Result<ManualRemoval, String> {
        let removal = self.package_store().ok_or_else(|| String::from("system volume unavailable"))?
            .remove(name).map_err(|err| format!("system volume: {err:?}"))?;
        Ok(match removal {
            Removal::Absent => ManualRemoval::Absent,
            Removal::Removed => ManualRemoval::Removed,
            Removal::RemovedReclaimDeferred => ManualRemoval::ReclaimDeferred,
        })
    }

    fn exec_manual(
        &mut self, fs: &mut orbita_fs::MemoryVolume, name: PackageName<'_>,
        env: &orbita_shell::ShellEnvironment, args: &[String],
    ) -> Result<Option<(i32, String)>, String> {
        let Some(mut store) = self.package_store() else { return Ok(None) };
        let Some(bytes) = store.load(name).map_err(|err| format!("run: manual package {err:?}"))?
            else { return Ok(None) };
        let binary = Self::parse_manual(name, &bytes).map_err(|err| format!("run: {err}"))?;
        self.launch(fs, &binary, true, env, args).map(Some)
    }

    fn process_rows(&mut self) -> Vec<(u32, String, String)> {
        self.process_engine
            .as_ref()
            .map(|engine| engine.snapshot())
            .unwrap_or_default()
    }

    fn ping(&mut self, target: &str) -> String {
        self.ping_once(target)
    }
}

impl KernelShellHost<'_> {
    /// Lend only the protected system volume, never the delivery image.
    fn package_store(&mut self) -> Option<ManualPackageStore<'_, AhciSectorDisk>> {
        if cfg!(feature = "live-usb") { return None; }
        self.system_disk.as_mut().map(|(fs, disk)| ManualPackageStore::new(&mut **fs, &mut **disk))
    }

    /// Check size, ORBEXEC format and identity without granting root privileges.
    fn parse_manual(name: PackageName<'_>, bytes: &[u8]) -> Result<orbita_process::OrbExec, String> {
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
            return Err(String::from("manual package has invalid length"));
        }
        let binary = orbita_process::OrbExec::parse(bytes)
            .map_err(|_| String::from("invalid ORBEXEC image"))?;
        if binary.name() != name.as_str() || binary.requires_root() || binary.payload().is_empty() {
            return Err(String::from("manual package name, privileges or payload invalid"));
        }
        Ok(binary)
    }

    /// Launch through the existing native loader, requiring ring 3 for disk packages.
    fn launch(
        &mut self, fs: &mut orbita_fs::MemoryVolume, binary: &orbita_process::OrbExec, manual: bool,
        env: &orbita_shell::ShellEnvironment, args: &[String],
    ) -> Result<(i32, String), String> {
        let net_info = self.net_stack.summary();
        // `run` executes as a ring-3 user process when the app region is
        // USER-mapped (post stage-A switch); falls back to ring 0.
        let ring3 = crate::paging_setup::app_region_is_user();
        if !ring3 && (manual || binary.manifest().get("requires").is_some_and(|s| s == "ring3")) {
            return Err(String::from("run: package requires ring 3"));
        }
        if cfg!(feature = "live-usb") && !ring3 {
            return Err(String::from("run: native applications need a ring-3 address space in live mode"));
        }
        let startup = orbita_process::startup::Startup::new(binary.name(), args.iter().map(String::as_str),
            env.vars().iter().map(|(k, v)| (k.as_str(), v.as_str())))?;
        if self.background == Some(true) {
            return crate::abi::start_background(binary.name(), net_info, binary.payload(), startup)
                .map(|message| (0, message));
        }
        let run = crate::abi::exec_native(fs, net_info, binary.payload(), ring3, startup)?;
        let output = run.stdout.join("\n");
        println!("Orbita OS: app {} exited with code {}", binary.name(), run.code);
        Ok((run.code, output))
    }

    /// One bounded ping attempt: ARP-resolve the target if needed, send an
    /// ICMP echo request, and poll the NIC until a reply or timeout.
    fn ping_once(&mut self, target: &str) -> String {
        let Some(nic) = self.live_nic.as_mut() else {
            return String::from("ping: no live network interface (e1000 not bound)");
        };
        let octets: Vec<u8> = target
            .split('.')
            .filter_map(|part| part.parse::<u8>().ok())
            .collect();
        if octets.len() != 4 {
            return format!("ping: invalid address `{target}`");
        }
        let destination = Ipv4Address::new([octets[0], octets[1], octets[2], octets[3]]);

        // Resolve via ARP first (bounded poll loop; QEMU answers fast).
        if self.net_stack.arp.lookup(destination.0).is_none() {
            self.net_stack.send_arp_request(destination);
            flush_tx(self.net_stack, nic);
            for _ in 0..2_000_000 {
                for frame in nic.poll_rx() {
                    let _ = self.net_stack.receive(&frame);
                }
                if self.net_stack.arp.lookup(destination.0).is_some() {
                    break;
                }
                core::hint::spin_loop();
            }
        }

        let sent = self.net_stack.send_icmp_echo_request(destination, 0x0B17, 1);
        if !sent {
            return format!("ping {target}: arp resolution failed");
        }
        flush_tx(self.net_stack, nic);

        for _ in 0..4_000_000 {
            for frame in nic.poll_rx() {
                for event in self.net_stack.receive(&frame) {
                    if let StackEvent::IcmpEchoReply { source, .. } = event {
                        if source == destination {
                            let stats = nic.stats();
                            return format!(
                                "64 bytes from {target}: icmp_seq=1 (rx={} tx={})",
                                stats.rx_frames, stats.tx_frames
                            );
                        }
                    }
                }
            }
            core::hint::spin_loop();
        }
        format!("ping {target}: request timed out")
    }
}

/// Push every queued TX frame through the NIC.
fn flush_tx(net_stack: &mut NetworkStack, nic: &mut orbita_hw::E1000) {
    while let Some(frame) = net_stack.take_tx_frame() {
        nic.send(&frame);
    }
}
