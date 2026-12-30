//! Trusted, fixed-document test of the complete transport. This is the
//! optional Linux host harness; the kernel supplies an independent port.
use super::*;
use crate::system::{V8_REPLY_LIMIT, V8_REQUEST_LIMIT, V8Port};
use core::task::Poll;
use std::{
    env,
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
    thread,
    time::{Duration, Instant},
};

struct Port {
    child: Child,
    submit: SyncSender<Vec<u8>>,
    replies: Receiver<Vec<u8>>,
    local: bool,
    awaiting_reply: bool,
}

impl V8Port for Port {
    fn modules(&self) -> bool {
        self.local
    }
    fn inspector(&self) -> bool {
        self.local
    }
    fn stack_stepping(&self) -> bool {
        self.local
    }
    #[cfg(feature = "web-timing")]
    fn exception_kinds(&self) -> bool {
        self.local
    }
    #[cfg(feature = "web-request-profile")]
    fn late_exception_kinds(&self) -> bool {
        self.local && env::var_os("ORBITA_V8_TEST_LATE_KINDS").is_some()
    }
    #[cfg(feature = "web-request-profile")]
    fn late_throw(&self) -> bool {
        self.local && env::var_os("ORBITA_V8_TEST_LATE_THROW").is_some()
    }
    #[cfg(feature = "web-timing")]
    fn startup_timing(&self) -> bool {
        self.local
    }
    #[cfg(feature = "web-timing")]
    fn reference_globals(&self) -> bool {
        self.local
    }
    #[cfg(feature = "web-timing")]
    fn api_clues(&self) -> bool {
        self.local
    }
    fn request_limit(&self) -> usize {
        if self.local {
            orbita_abi::nr::SCRIPT_REQUEST_LIMIT
        } else {
            2_621_440
        }
    }
    fn send(&mut self, bytes: Vec<u8>) -> bool {
        if self.awaiting_reply || bytes.is_empty() || bytes.len() > V8_REQUEST_LIMIT {
            return false;
        }
        self.awaiting_reply = self.submit.try_send(bytes).is_ok();
        self.awaiting_reply
    }
    fn receive(&mut self) -> Poll<Result<Vec<u8>, ()>> {
        if self.local && self.awaiting_reply {
            // Fixed-document integration tests advance a simulated clock at
            // each poll. Wait for this single reply without advancing it.
            self.awaiting_reply = false;
            return Poll::Ready(
                self.replies
                    .recv_timeout(Duration::from_secs(8))
                    .map_err(|_| ()),
            );
        }
        match self.replies.try_recv() {
            Ok(data) => {
                self.awaiting_reply = false;
                Poll::Ready(Ok(data))
            }
            Err(TryRecvError::Disconnected) => Poll::Ready(Err(())),
            Err(TryRecvError::Empty) => Poll::Pending,
        }
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start() -> Port {
    let root = std::path::PathBuf::from(
        env::var_os("ORBITA_V8_TEST_ROOT").expect("missing trusted V8 tree"),
    );
    assert!(root.is_absolute() && root.join("home/v8").is_file());
    let mut command = Command::new("bwrap");
    command
        .args([
            "--unshare-all",
            "--new-session",
            "--die-with-parent",
            "--clearenv",
            "--ro-bind",
        ])
        .arg(&root)
        .args(["/", "--proc", "/proc", "--dev", "/dev"]);
    // The upstream fixture carries its own loader. A standalone worker
    // needs only /home/v8, still inside the very same read-only sandbox.
    worker_command(
        &mut command,
        root.join("lib64/ld-linux-x86-64.so.2").is_file(),
    );
    connect(&mut command, false)
}

fn worker_command(command: &mut Command, has_loader: bool) {
    if has_loader {
        command.args([
            "/lib64/ld-linux-x86-64.so.2",
            "--library-path",
            "/lib/x86_64-linux-gnu",
        ]);
    }
    command.arg("/home/v8");
}

#[test]
fn static_and_dynamic_workers_both_run_under_bubblewrap() {
    for has_loader in [false, true] {
        let mut command = Command::new("bwrap");
        command.arg("--clearenv");
        worker_command(&mut command, has_loader);
        let args: Vec<_> = command.get_args().map(|s| s.to_str().unwrap()).collect();
        assert_eq!(command.get_program(), "bwrap");
        if has_loader {
            assert_eq!(
                args,
                [
                    "--clearenv",
                    "/lib64/ld-linux-x86-64.so.2",
                    "--library-path",
                    "/lib/x86_64-linux-gnu",
                    "/home/v8",
                ]
            );
        } else {
            assert_eq!(args, ["--clearenv", "/home/v8"]);
        }
    }
}

// Opt in only for developer-owned, fixed test pages. The explicit test
// executable is the static SDK pipe build, never a downloaded page or a
// guest image. The isolated test above still requires bubblewrap.
#[cfg(not(feature = "quickjs"))]
pub(super) fn local() -> Option<Box<dyn V8Port>> {
    let binary = std::path::PathBuf::from(env::var_os("ORBITA_V8_TEST_PIPE")?);
    assert!(binary.is_absolute() && binary.is_file());
    let mut command = Command::new(binary);
    command.env_clear().current_dir("/");
    Some(Box::new(connect(&mut command, true)))
}

fn connect(command: &mut Command, local: bool) -> Port {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("cannot start the selected test worker");
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let (submit, requests) = sync_channel::<Vec<u8>>(1);
    let (answer, replies) = sync_channel(1);
    thread::spawn(move || {
        while let Ok(data) = requests.recv() {
            let mut len = [0; 4];
            if input.write_all(&(data.len() as u32).to_le_bytes()).is_err()
                || input.write_all(&data).is_err()
                || output.read_exact(&mut len).is_err()
            {
                break;
            }
            let n = u32::from_le_bytes(len) as usize;
            if !(1..=V8_REPLY_LIMIT).contains(&n) {
                break;
            }
            let mut body = vec![0; n];
            if output.read_exact(&mut body).is_err() || answer.send(body).is_err() {
                break;
            }
        }
    });
    Port {
        child,
        submit,
        replies,
        local,
        awaiting_reply: false,
    }
}

fn until(tab: &mut Tab, sys: &mut Broker, title: &str) {
    let start = Instant::now();
    while tab.document.title != title {
        tab.session.now = start.elapsed().as_millis() as u64 + 100;
        tab.poll(sys);
        assert!(tab.session.fault.is_none(), "{:?}", tab.session.fault);
        assert_eq!(tab.session.errors, 0);
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "missing expected DOM update"
        );
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
#[ignore = "requires a trusted locally built V8 worker and bubblewrap"]
fn isolated_v8_tab() {
    let _gate = JS_SLOT.lock().unwrap();
    let mut sys = Broker {
        v8: Some(Box::new(start())),
        ..Default::default()
    };
    let mut tab = Tab::blank(1);
    tab.history[0] = BASE.into();
    tab.prefs.scripts = true;
    tab.accept(
        r#"<title>Start</title><button id=inc>plus</button>
    <canvas width=2 height=1 id=paint></canvas>
    <script>
    if (typeof require!=="undefined" || typeof process!=="undefined" ||
       typeof __orbitaURL!=="undefined" || typeof __orbitaRandom!=="undefined" ||
       typeof read!=="undefined") throw Error();
    if (location.href!=="https://example.test/lesson" ||
        new URL("/news",location.href).href!=="https://example.test/news" ||
        !CSS.supports("color","red")) throw Error();
    const view=new Uint8Array(24);
    crypto.getRandomValues(view.subarray(4,20));
    if (view[0] || view[23] || !view.some(v=>v)) throw Error();
    const s="привет 雪";
    if (new TextDecoder().decode(new TextEncoder().encode(s))!==s ||
        atob(btoa("abc"))!=="abc") throw Error();
    localStorage.setItem("greeting",s);
    const ctx=document.getElementById("paint").getContext("2d");
    ctx.fillStyle="red";
    ctx.fillRect(0,0,2,1);
    if (!ctx.canvas.toDataURL().startsWith("data:image/png")) throw Error();
    document.getElementById("inc").addEventListener("click",async ev=>{
        ev.preventDefault();
        await Promise.resolve();
        document.title=localStorage.getItem("greeting");
    });
    // Require a second OBV1 turn. The first valid post must arrive after
    // the script's microtask checkpoint with the send-time snapshot.
    let checkpoint=false;
    const message={title:"Ready"};
    window.addEventListener("message",event=>{
        if(!checkpoint || !(event instanceof MessageEvent) || event.source!==window ||
           event.target!==self || event.origin!=="https://example.test" ||
           event.data.title!=="Ready" || event.ports.length) throw Error();
        document.title=event.data.title;
    },{once:true});
    try { postMessage(view,"*",[view.buffer]); throw Error(); }
    catch(e) { if(e.name!=="DataCloneError" || view.byteLength!==24) throw e; }
    self.postMessage("wrong","https://example.test:444");
    top.postMessage(message,{targetOrigin:"HTTPS://EXAMPLE.TEST:443/other"});
    message.title="changed";
    Promise.resolve().then(()=>{checkpoint=true});
    </script>"#
            .as_bytes()
            .to_vec(),
        "text/html",
    )
    .unwrap();
    until(&mut tab, &mut sys, "Ready");
    assert!(sys.v8.is_none());
    let target = tab
        .document
        .tree
        .nodes
        .iter()
        .find(|node| node.get("id") == "inc")
        .unwrap()
        .key;
    tab.session.push(script::Event {
        kind: "click",
        target,
        ..Default::default()
    });
    until(&mut tab, &mut sys, "привет 雪");
    assert!(sys.requests.is_empty() && sys.posts.is_empty() && sys.routes.is_empty());
}
