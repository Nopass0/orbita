//! Exercise the real media path in a WebDriver session. Only the test
//! command reaches this module. The browser never evaluates these scripts.
use super::{Duration, Instant, Servo, Store, emit, probe_field};

const CLICK: &str = r#"{"actions":[{"type":"pointer","id":"mouse","parameters":{"pointerType":"mouse"},"actions":[{"type":"pointerMove","x":160,"y":120,"duration":0},{"type":"pointerDown","button":0},{"type":"pointerUp","button":0}]}]}"#;
const PROGRESS: &str = r#"{"script":"const v=document.querySelector('video'); return [v.videoWidth,v.videoHeight,v.readyState,Math.round(v.currentTime*1000),v.error?.code||0,window.playback||'initial',[v.paused,v.seeking,v.ended,Math.round(v.duration*1000),window.ticks||0].join('/')].join(' ');","args":[]}"#;
const RESUME: &str = r#"{"script":"window.continuePlayback();","args":[]}"#;

fn position(reply: &str) -> Result<Option<u32>, String> {
    let invalid = || "invalid media progress".to_string();
    let value = probe_field(reply, "\"value\"").ok_or_else(invalid)?;
    let fields = value.split_ascii_whitespace().collect::<Vec<_>>();
    let [width, height, ready, position, error, state, status] = fields.as_slice() else {
        return Err(invalid());
    };
    let ms = position.parse::<u32>().map_err(|_| invalid())?;
    if *error != "0" || state.ends_with("Error") {
        return Err(format!("Servo playback failed: {value}"));
    }
    Ok((*width == "160"
        && *height == "90"
        && matches!(*ready, "2" | "3" | "4")
        && *state == "sample"
        && status.starts_with("true/false/false/")
        && ms > 0)
        .then_some(ms))
}

pub(in crate::graphics) fn run(root: &Store, trace: bool) -> Result<(), String> {
    let mut engine = Servo { root: root.clone() }.start_with_trace(320, 240, trace)?;
    let path = engine.probe_start(r#"{"capabilities":{}}"#)?;
    engine.probe_command(
        "POST",
        &format!("{path}/url"),
        r#"{"url":"file:///home/media.html"}"#,
    )?;
    engine.probe_command("POST", &format!("{path}/actions"), CLICK)?;
    let until = Instant::now() + Duration::from_secs(40);
    let mut first: Option<(u32, String)> = None;
    for _ in 0..64 {
        if Instant::now() >= until {
            break;
        }
        engine.advance(100)?;
        let reply = engine.probe_command("POST", &format!("{path}/execute/sync"), PROGRESS)?;
        println!(
            "elf: media playback {}",
            reply.chars().take(150).collect::<String>()
        );
        let Some(ms) = position(&reply)? else {
            continue;
        };
        if let Some((then, previous)) = &first {
            if ms.saturating_sub(*then) < 100 {
                continue;
            }
            let current = capture(&mut engine, &path)?;
            if *previous != current {
                println!("elf: Servo WebM two frames 160x90 {then} {ms}");
                return emit("base64", current.as_bytes());
            }
        } else {
            first = Some((ms, capture(&mut engine, &path)?));
            engine.probe_command("POST", &format!("{path}/execute/sync"), RESUME)?;
        }
    }
    Err("Servo did not return two distinct playing WebM frames".into())
}

fn capture(engine: &mut super::Session, path: &str) -> Result<String, String> {
    // A paused video may not schedule a paint. Bound Servo's pre-capture
    // requestAnimationFrame wait, then restore the session's script budget.
    let timeouts = format!("{path}/timeouts");
    engine.probe_command("POST", &timeouts, r#"{"script":45}"#)?;
    let image = engine.probe_frame(path)?;
    engine.probe_command("POST", &timeouts, r#"{"script":30000}"#)?;
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_requires_playing_video_with_expected_dimensions_and_a_clock() {
        let reply = |s: &str| position(&format!(r#"{{"value":"{s}"}}"#));
        assert_eq!(reply("160 90 4 1200 0 sample true/false/false/2408/5"), Ok(Some(1200)));
        for state in [
            "160 90 4 1234 0 sample true/true/false/2408/5",
            "160 90 4 1234 0 sample true/false/true/2408/5",
            "160 90 1 124 0 playing maybe",
            "160 90 4 0 0 playing maybe",
            "160 90 4 234 0 waiting maybe",
            "320 90 4 270 0 playing maybe",
        ] {
            assert_eq!(reply(state), Ok(None));
        }
        for state in [
            "0 0 0 0 4 error unsupported",
            "0 0 0 0 0 NotAllowedError maybe",
            "160 90 4 abc 0 playing maybe",
            "missing",
        ] {
            assert!(reply(state).is_err());
        }
    }
}
