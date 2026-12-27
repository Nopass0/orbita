//! Linux-only harness for a trusted V8 test executable with framed pipes.
//! This transport and its command line are never shipped in Orbita.
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    thread::{self, JoinHandle},
    time::Duration,
};

use super::{HEADER, nr};

pub(super) struct Port {
    child: Child,
    send: Option<SyncSender<Vec<u8>>>,
    receive: Receiver<Vec<u8>>,
    thread: Option<JoinHandle<()>>,
    starting: bool,
}

impl Port {
    pub fn new() -> Option<Self> {
        let path = PathBuf::from(std::env::var_os("ORBITA_V8_CLIENT")?);
        if !path.is_absolute() || path.is_symlink() || !path.is_file() {
            return None;
        }
        let mut child = Command::new(path)
            .arg("--sdk-client")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut input = child.stdin.take()?;
        let mut output = child.stdout.take()?;
        let (send, requests) = mpsc::sync_channel::<Vec<u8>>(1);
        let (replies, receive) = mpsc::sync_channel(1);
        let thread = thread::spawn(move || {
            while let Ok(packet) = requests.recv() {
                let mut length = [0; 4];
                if input
                    .write_all(&(packet.len() as u32).to_le_bytes())
                    .is_err()
                    || input.write_all(&packet).is_err()
                    || output.read_exact(&mut length).is_err()
                {
                    break;
                }
                let length = u32::from_le_bytes(length) as usize;
                if !(HEADER..=nr::SCRIPT_REPLY_LIMIT).contains(&length) {
                    break;
                }
                let mut bytes = vec![0; length];
                if output.read_exact(&mut bytes).is_err() || replies.send(bytes).is_err() {
                    break;
                }
            }
        });
        Some(Self {
            child,
            send: Some(send),
            receive,
            thread: Some(thread),
            starting: true,
        })
    }

    pub fn exchange(&mut self, packet: &[u8]) -> Option<Vec<u8>> {
        self.send.as_ref()?.send(packet.to_vec()).ok()?;
        // Reading the test executable and initializing the isolate may
        // stall on a busy CI runner. This allowance can be used only once.
        // A late parser script must still be interruptible before the
        // request deadline for a following stylesheet.
        let cold = std::mem::take(&mut self.starting);
        let timeout = Duration::from_secs(if cold { 8 } else { 2 });
        self.receive
            .recv_timeout(timeout)
            .map_err(|why| {
                #[cfg(test)]
                eprintln!(
                    "V8 host exchange failed ({why}, cold={cold}, status={:?})",
                    self.child.try_wait()
                );
                #[cfg(not(test))]
                let _ = why;
            })
            .ok()
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        self.send.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
