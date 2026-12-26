//! Real QuickJS, HTMLVideoElement, camera JPEG decoding and trusted buttons.
use super::*;

const PAGE: &str = r#"<title>waiting</title>
<video autoplay width="300" height="180"></video>
<script>
(async()=>{
 const media=navigator.mediaDevices;
 const stream=await media.getUserMedia({video:{width:{ideal:640}},audio:false});
 const [track]=stream.getVideoTracks(), video=document.querySelector("video");
 const devices=await media.enumerateDevices();
 if(!(stream instanceof MediaStream) || !(track instanceof MediaStreamTrack) ||
    track.readyState!=="live" || !stream.active || devices.length!==1 ||
    stream.getTrackById(track.id)!==track || stream.getAudioTracks().length) throw Error("track");
 track.onended=()=>document.title="revoked";
 video.srcObject=stream;
 await video.play();
 const photo=await new ImageCapture(track).takePhoto();
 const bytes=await photo.bytes();
 if(video.srcObject!==stream || video.paused || !video.videoWidth ||
    track.getSettings().width!==video.videoWidth ||
    photo.type!=="image/jpeg" || bytes.length<100 || bytes[0]!==255 ||
    bytes[1]!==216 || bytes[bytes.length-1]!==217) throw Error("photo");
 document.title="live";
 document.body.onclick=()=>{track.stop();document.title=track.readyState;};
})().catch(e=>document.title=e.name);
</script>"#;

fn jpeg() -> Vec<u8> {
    let avi = include_bytes!("../../video/spiral.avi");
    let at = avi.windows(4).position(|w| w == b"movi").unwrap() + 4;
    let size = u32::from_le_bytes(avi[at + 4..at + 8].try_into().unwrap()) as usize;
    avi[at + 8..at + 8 + size].to_vec()
}

struct Device {
    app: BrowserApp,
    sys: Broker,
    ui: Ui,
    settings: Settings,
    focus: bool,
}
impl Device {
    fn new(html: &str, phone: bool) -> Self {
        let mut sys = Broker {
            camera_jpeg: Some(jpeg()),
            ..Default::default()
        };
        let mut app = BrowserApp::new(None, &mut sys);
        app.tabs[0] = start(html);
        app.tabs[0].epoch = 23;
        let mut ui = Ui::new();
        ui.touch = phone;
        let mut test = Self {
            app,
            sys,
            ui,
            settings: Settings::default(),
            focus: true,
        };
        test.step(None, false);
        test.drain();
        test.step(None, false);
        test
    }

    fn drain(&mut self) {
        let tab = &mut self.app.tabs[0];
        drain(tab, &mut self.sys);
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
    }

    fn step(&mut self, mouse: Option<Vec2>, down: bool) {
        let width = if self.ui.touch { 390 } else { 900 };
        let input = FrameInput {
            time: self.ui.now + 0.1,
            width,
            height: 750,
            scale: 1.,
            mouse,
            buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
            ..Default::default()
        };
        self.ui.begin(&input);
        self.app.ui(
            &mut AppCx {
                ui: &mut self.ui,
                sys: &mut self.sys,
                settings: &mut self.settings,
                stats: &Stats::default(),
                requests: &mut Vec::new(),
                focused: self.focus,
                wid: 12,
            },
            Rect::new(0., 0., width as f32, 750.),
        );
        self.ui.end();
    }
    fn click(&mut self, x: f32, y: f32) {
        self.step(Some(Vec2::new(x, y)), true);
        self.step(Some(Vec2::new(x, y)), false);
    }
    fn respond(&mut self, yes: bool) {
        assert!(self.app.tabs[0].session.camera.active());
        assert!(self.sys.camera_reads.is_empty());
        for _ in 0..6 {
            self.step(None, false);
        }
        if self.ui.touch {
            self.click(if yes { 275. } else { 110. }, 685.)
        } else {
            self.click(if yes { 555. } else { 350. }, 493.)
        }
        for _ in 0..7 {
            self.step(None, false);
            self.drain();
        }
    }
    fn title(&self) -> &str {
        &self.app.tabs[0].document.title
    }
}

#[test]
fn foreground_site_needs_consent_before_camera_and_photos_end_on_blur() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    for phone in [true, false] {
        let mut d = Device::new(PAGE, phone);
        if phone {
            // The opening gesture cannot accept the prompt by accident.
            d.click(275., 685.);
            assert!(d.sys.camera_reads.is_empty());
        }
        d.respond(true);
        assert_eq!(
            d.title(),
            "live",
            "phone={phone}, reads={:?}",
            d.sys.camera_reads
        );
        let reads = d.sys.camera_reads.len();
        assert!(reads >= 2);
        assert!(
            d.sys
                .camera_reads
                .iter()
                .all(|id| *id == d.sys.camera_reads[0])
        );
        d.focus = false;
        d.step(None, false);
        d.drain();
        assert_eq!(d.title(), "revoked");
        assert!(!d.app.tabs[0].session.camera.active());
        d.focus = true;
        d.step(None, false);
        assert_eq!(d.sys.camera_reads.len(), reads);
    }
}

#[test]
fn denied_blocked_offline_and_incompatible_requests_have_distinct_results() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut d = Device::new(PAGE, true);
    d.respond(false);
    assert_eq!(d.title(), "NotAllowedError");
    assert!(d.sys.camera_reads.is_empty());
    let mut d = Device::new(PAGE, true);
    d.settings.allow_camera_requests(false);
    d.step(None, false);
    d.drain();
    assert_eq!(d.title(), "NotAllowedError");
    assert!(d.sys.camera_reads.is_empty());
    let mut d = Device::new(PAGE, true);
    d.sys.camera_jpeg = None;
    d.respond(true);
    assert_eq!(d.title(), "NotFoundError");
    assert_eq!(d.sys.camera_reads.len(), 1);
    let mut d = Device::new(&PAGE.replace("ideal:640", "exact:99999"), true);
    d.respond(true);
    assert_eq!(d.title(), "OverconstrainedError");
    assert!(!d.app.tabs[0].session.camera.active());
    let d = Device::new(&PAGE.replace("audio:false", "audio:true"), true);
    assert_eq!(d.title(), "NotFoundError");
    assert!(d.sys.camera_reads.is_empty());
}

#[test]
fn rejection_handler_cannot_reopen_the_permission_sheet() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut d = Device::new(
        r#"<title>waiting</title><script>
    async function ask(){await navigator.mediaDevices.getUserMedia({video:true});}
    ask().catch(ask).catch(e=>document.title=e.name);
    </script>"#,
        true,
    );
    d.respond(false);
    assert_eq!(d.title(), "NotAllowedError");
    assert!(!d.app.tabs[0].session.camera.active());
    assert!(d.sys.camera_reads.is_empty());
}
