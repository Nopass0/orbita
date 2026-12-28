use super::*;
use crate::{gfx::bitmap::crc32, shell::profile};
use alloc::vec::Vec;

fn fixture(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
    let mut file = Vec::from(&b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0"[..]);
    file.extend(channels.to_le_bytes());
    file.extend(rate.to_le_bytes());
    file.extend((rate * u32::from(channels) * 2).to_le_bytes());
    file.extend((channels * 2).to_le_bytes());
    file.extend(16u16.to_le_bytes());
    file.extend(b"JUNK\x01\0\0\0x\0data");
    file.extend((samples.len() as u32 * 2).to_le_bytes());
    file.extend(samples.iter().flat_map(|v| v.to_le_bytes()));
    let size = (file.len() - 8) as u32;
    file[4..8].copy_from_slice(&size.to_le_bytes());
    file
}

fn pcm() -> Settings {
    let mut settings = Settings::default();
    settings.mixer.pcm = true;
    settings.sounds = false;
    settings.volume = 1.;
    settings
}

#[test]
fn wave_validates_declared_size_stride_byte_rate_and_partial_frames() {
    let f = fixture(44100, 2, &[1, -1, 3, -3]);
    assert!(Wave::parse(f.clone()).is_some());
    for end in 0..f.len() {
        assert!(Wave::parse(f[..end].to_vec()).is_none());
    }
    for index in [0, 4, 8, 12, 16, 20, 22, 24, 28, 32, 34, 40, 46, 50] {
        let mut corrupt = f.clone();
        corrupt[index] ^= 255;
        assert!(Wave::parse(corrupt).is_none(), "field {index}");
    }
    assert!(Wave::parse(fixture(48000, 2, &[1, 2, 3])).is_none());
    assert!(Wave::parse(fixture(48000, 2, &[])).is_none());
    assert!(Wave::parse(fixture(7999, 1, &[0])).is_none());
    assert!(Wave::parse(fixture(96001, 1, &[0])).is_none());
}

#[test]
fn mono_interpolates_without_copying_a_second_clip_and_stereo_keeps_channels() {
    let mut mono = Wave::parse(fixture(24000, 1, &[-30000, 30000])).unwrap();
    for sample in [-30000, 0, 30000, 30000] {
        assert_eq!(mono.next(), Some([sample, sample]));
    }
    assert_eq!(mono.next(), None);
    let mut stereo = Wave::parse(fixture(96000, 2, &[1, 2, 3, 4, 5, 6, 7, 8])).unwrap();
    assert_eq!(stereo.next(), Some([1, 2]));
    assert_eq!(stereo.next(), Some([5, 6]));
    assert_eq!(stereo.next(), None);
}

#[test]
fn two_live_streams_mix_then_saturate_and_muted_channels_advance() {
    let mut audio = Audio::default();
    let mut s = pcm();
    audio.voices[Source::Terminal as usize].clip =
        Wave::parse(fixture(48000, 2, &[30000, -30000].repeat(6)));
    audio.voices[Source::Files as usize].clip =
        Wave::parse(fixture(48000, 1, &[20000, -20000, 4000, 2000, 3000, 1000]));
    let mut frame = [0; 2];
    let mut check = |s: &mut Settings, expected| {
        assert!(audio.render(s, &mut frame));
        assert_eq!(frame, expected);
    };
    check(&mut s, [32767, -10000]);
    check(&mut s, [10000, -32768]);
    Desktop::shell_command(&mut s, "mixer master 50");
    Desktop::shell_command(&mut s, "mixer terminal 10");
    check(&mut s, [3500, 500]);
    Desktop::shell_command(&mut s, "mixer terminal mute");
    check(&mut s, [1000, 1000]);
    Desktop::shell_command(&mut s, "mixer master mute");
    check(&mut s, [0, 0]);
    Desktop::shell_command(&mut s, "mixer terminal unmute");
    Desktop::shell_command(&mut s, "mixer master unmute");
    check(&mut s, [2000, -1000]);
    assert!(!audio.render(&mut s, &mut frame));
    assert!(!audio.prepare(&mut s));
}

#[test]
fn invalid_commands_cannot_change_state_and_pit_has_no_fake_volume() {
    let mut s = Settings::default();
    let initial = s;
    for command in ["mixer terminal mute", "mixer master 22", "mixer files test"] {
        Desktop::shell_command(&mut s, command);
        assert_eq!(s, initial);
    }
    let mut s = pcm();
    let initial = s;
    for command in [
        "mixer master 101",
        "mixer editor -2",
        "mixer foo test",
        "mixer files mute extra",
    ] {
        Desktop::shell_command(&mut s, command);
        assert_eq!(s, initial);
    }
}

#[test]
fn v1_defaults_to_unity_and_v2_restores_gains_without_forging_hardware() {
    let mut s = pcm();
    Desktop::shell_command(&mut s, "mixer video 23");
    Desktop::shell_command(&mut s, "mixer terminal mute");
    Desktop::shell_command(&mut s, "mixer master mute");
    let record = profile::encode(&s);
    let mut restored = Settings::default();
    assert!(profile::restore(&mut restored, &record));
    assert_eq!(restored.mixer.levels, s.mixer.levels);
    assert!(!restored.mixer.pcm);
    assert!(restored.mixer.muted);
    let mut v2 = [0; 28];
    v2[..24].copy_from_slice(&record[..24]);
    v2[4] = 2;
    let check = crc32(&v2[..24]);
    v2[24..].copy_from_slice(&check.to_le_bytes());
    assert!(profile::restore(&mut restored, &v2));
    assert_eq!(restored.mixer.levels, s.mixer.levels);
    assert!(restored.mixer.muted);
    let mut bad = v2;
    bad[18] = 129 + 100;
    let checksum = crc32(&bad[..24]);
    bad[24..].copy_from_slice(&checksum.to_le_bytes());
    let before = restored;
    assert!(!profile::restore(&mut restored, &bad));
    assert_eq!(restored, before);
    let mut old = [0; 24];
    old[..17].copy_from_slice(&record[..17]);
    old[4] = 1;
    let checksum = crc32(&old[..20]);
    old[20..].copy_from_slice(&checksum.to_le_bytes());
    assert!(profile::restore(&mut restored, &old));
    assert_eq!(restored.mixer, Mixer::default());
}

#[test]
fn video_obeys_its_own_gain_and_only_the_owning_window_can_stop_it() {
    let mut audio = Audio::default();
    let mut settings = pcm();
    Desktop::shell_command(&mut settings, "mixer video 25");
    audio.video(1, Some(AudioTrack::test_track()));
    audio.video(2, Some(AudioTrack::test_track()));
    let mut block = [0; 96];
    assert!(audio.render(&mut settings, &mut block));
    assert_eq!(block, [512; 96], "two playing windows must be mixed");
    audio.video(2, Some(AudioTrack::test_track()));
    assert_eq!(audio.video.len(), 2, "seek replaces its own stream");
    audio.video(1, None);
    assert!(audio.prepare(&mut settings));
    assert!(audio.render(&mut settings, &mut block));
    assert_eq!(block, [256; 96]);
    audio.video(2, None);
    assert!(!audio.prepare(&mut settings));
}

#[test]
fn cue_timing_is_in_samples_and_inactive_output_leaves_the_buffer_untouched() {
    let mut audio = Audio::default();
    let mut settings = pcm();
    settings.sounds = true;
    assert!(audio.prepare(&mut settings));
    let mut block = [0; 960];
    let mut blocks = 0;
    while audio.render(&mut settings, &mut block) {
        assert!(block.iter().any(|s| *s != 0));
        blocks += 1;
    }
    assert_eq!(blocks, 43);
    assert!(block[192..].iter().all(|s| *s == 0));
    assert!(!audio.prepare(&mut settings));
    assert!(!audio.render(&mut settings, &mut block));
    let mut check = [12; 3];
    assert!(!audio.render(&mut settings, &mut check));
    assert_eq!(check, [12; 3]);
}

#[cfg(feature = "system")]
#[test]
fn playback_accepts_literal_paths_and_keeps_old_clip_on_failed_replacement() {
    let mut d = Desktop::new(crate::system::DemoSystem::boxed());
    let path = "/home/user/тест 1.wav";
    d.sys
        .write_file(path, &fixture(48000, 1, &[30, 60]))
        .unwrap();
    d.play(Source::Files, Some(path.into()));
    assert_eq!(d.notices[0].status, Status::Warning);
    d.settings = pcm();
    d.play(Source::Files, Some(path.into()));
    d.play(Source::Files, Some("/home/user/missing.wav".into()));
    assert_eq!(d.notices.len(), 2);
    let mut samples = [0; 4];
    assert!(d.audio.render(&mut d.settings, &mut samples));
    assert_eq!(samples, [30, 30, 60, 60]);
    d.play(Source::Files, None);
    assert!(!d.audio.prepare(&mut d.settings));
}

#[cfg(feature = "system")]
#[test]
fn do_not_disturb_suppresses_app_cues_and_progress_is_silent() {
    let mut d = Desktop::new(crate::system::DemoSystem::boxed());
    d.settings = pcm();
    d.settings.sounds = true;
    d.audio.audible = Some(true);
    let notice = Notice::new("Saved", "file.md", Status::Success).from_app(AppKind::Editor);
    d.settings.dnd = true;
    d.notify(notice.clone());
    assert!(!d.audio.prepare(&mut d.settings));
    d.settings.dnd = false;
    let mut progress = notice.clone();
    progress.progress = Some(5);
    d.notify(progress);
    assert!(!d.audio.prepare(&mut d.settings));
    d.notify(notice);
    assert!(d.audio.prepare(&mut d.settings));
    assert!(d.audio.voices[Source::Editor as usize].cue.is_some());
    assert!(d.audio.voices[Source::Terminal as usize].cue.is_none());
}

#[cfg(feature = "system")]
#[test]
fn closing_video_window_releases_only_the_current_owner() {
    let mut d = Desktop::new(crate::system::DemoSystem::boxed());
    d.settings = pcm();
    let first = d.open(AppKind::Video, None);
    let second = d.open(AppKind::Video, None);
    d.audio.video(
        crate::shell::win_key(second, 0),
        Some(AudioTrack::test_track()),
    );
    d.close(first);
    assert!(d.audio.prepare(&mut d.settings));
    d.close(second);
    assert!(!d.audio.prepare(&mut d.settings));
}

#[cfg(feature = "system")]
#[test]
fn settings_controls_update_shared_master_and_only_the_target_row() {
    use crate::{
        FrameInput,
        apps::{AppCx, settings::SettingsApp},
        geom::{Rect, Vec2},
        input::MouseButtons,
        shell::Stats,
        tokens::ThemeMode,
        ui::Ui,
    };
    for (mode, lang) in [
        (ThemeMode::Dark, Language::Russian),
        (ThemeMode::Light, Language::English),
    ] {
        let mut ui = Ui::new();
        let mut sys = crate::system::DemoSystem::boxed();
        let mut app = SettingsApp::new(Some("sound"));
        let mut s = pcm();
        s.mode = mode;
        s.language = lang;
        let mut click = |settings: &mut Settings, x, y| {
            for button in [0, MouseButtons::LEFT, 0] {
                let input = FrameInput {
                    width: 1024,
                    height: 768,
                    scale: 1.,
                    time: ui.now + 0.1,
                    mouse: Some(Vec2::new(x, y)),
                    buttons: MouseButtons(button),
                    ..Default::default()
                };
                ui.begin(&input);
                ui.layer(1, ui.screen());
                app.ui(
                    &mut AppCx {
                        ui: &mut ui,
                        sys: sys.as_mut(),
                        settings,
                        stats: &Stats::default(),
                        requests: &mut Vec::new(),
                        focused: true,
                        wid: 21,
                    },
                    Rect::new(0., 0., 900., 630.),
                );
                ui.end();
            }
        };
        click(&mut s, 513., 86.);
        assert!((s.volume - 0.5).abs() < 0.01);
        click(&mut s, 513., 286.);
        assert_eq!(s.mixer.gain(Source::Terminal), 50);
        click(&mut s, 822., 286.);
        assert_eq!(s.mixer.gain(Source::Terminal), 0);
        assert_eq!(s.mixer.gain(Source::Files), 100);
        click(&mut s, 822., 286.);
        assert_eq!(s.mixer.gain(Source::Terminal), 50);
        click(&mut s, 738., 286.);
        assert_ne!(s.mixer.pending_test, 0);
        let saved = profile::encode(&s);
        s.mixer.sync_clients(&[(42, true), (43, true)], |pid| Some((u64::from(pid), "video")));
        click(&mut s, 513., 182.);
        assert_eq!(s.mixer.client_gain(42, 1.), 500_000);
        assert_eq!(s.mixer.client_gain(43, 1.), 1_000_000);
        click(&mut s, 822., 182.);
        assert_eq!(s.mixer.client_gain(42, 1.), 0);
        assert_eq!(s.mixer.client_gain(43, 1.), 1_000_000);
        assert_eq!(profile::encode(&s), saved);
        click(&mut s, 738., 182.);
        assert_eq!(s.mixer.client_gain(42, 1.), 1_000_000);
        assert_eq!(s.mixer.gain(Source::Video), 100);
        s.mixer.set_virtio_sound(false);
        s.volume = 1.;
        click(&mut s, 513., 86.);
        assert!((s.volume - 0.5).abs() < 0.01);
        click(&mut s, 738., 86.);
        assert_eq!(s.mixer.pending_test, 0);
        assert!(!s.mixer.pcm);
    }
}

#[test]
fn virtio_sound_is_detected_not_persisted_and_remembers_levels_when_absent() {
    let mut s = pcm();
    let saved = profile::encode(&s);
    s.mixer.set_virtio_sound(false);
    assert_eq!(profile::encode(&s), saved);
    assert_eq!(s.mixer.device(Language::English), "No audio output");
    assert!(!s.mixer.available() && !s.mixer.pcm && s.mixer.volume_supported());
    s.language = Language::English;
    assert_eq!(command(&mut s, "master", "43"), "master 43% · saved");
    assert_eq!(command(&mut s, "video", "52"), "video 52% · saved");
    assert_eq!(command(&mut s, "master", "test"), "No audio output");
    let mut audio = Audio::default();
    assert!(!audio.prepare(&mut s));
    assert!(!audio.render(&mut s, &mut [0; 4]));
    assert_eq!(s.mixer.pending_test, 0);
    let saved = profile::encode(&s);
    let mut attached = Settings::default();
    attached.mixer.set_virtio_sound(true);
    assert!(profile::restore(&mut attached, &saved));
    assert!(attached.mixer.available() && attached.mixer.pcm);
    assert_eq!(
        attached.mixer.device(Language::Russian),
        "VirtIO Sound · 48 kHz"
    );
    assert_eq!(attached.mixer.gain(Source::Video), 52);
    assert!((attached.volume - 0.43).abs() < 0.01);
    attached.mixer.test(Source::System);
    attached.mixer.set_virtio_sound(true);
    assert_ne!(attached.mixer.pending_test, 0);
    attached.mixer.set_virtio_sound(false);
    assert_eq!(attached.mixer.pending_test, 0);
    assert_eq!(attached.mixer.gain(Source::Video), 52);
    assert!(!attached.sounds);
    attached.set_output_enabled(true);
    assert!(!attached.sounds);
    assert!(!attached.mixer.available());
    let mut pc = Settings::default();
    assert!(profile::restore(&mut pc, &saved));
    assert!(pc.mixer.available() && !pc.mixer.pcm && !pc.mixer.volume_supported());
    assert_eq!(pc.mixer.device(Language::English), "PC speaker");
}

#[test]
fn pc_speaker_respects_master_system_and_channel_mutes_after_pcm_disappears() {
    let mut s = pcm();
    s.sounds = true;
    Desktop::shell_command(&mut s, "mixer system 35");
    Desktop::shell_command(&mut s, "mixer system mute");
    // PCM master remains enabled for media. PIT only has the system channel.
    assert!(s.output_enabled());
    s.mixer.pcm = false;
    assert!(!s.output_enabled());
    Desktop::shell_command(&mut s, "mixer master unmute");
    assert!(s.output_enabled());
    assert_eq!(s.mixer.gain(Source::System), 35);
    Desktop::shell_command(&mut s, "mixer master mute");
    assert!(!s.output_enabled());
    Desktop::shell_command(&mut s, "sound on");
    assert!(!s.output_enabled());
    s.volume = 0.;
    s.set_output_enabled(true);
    assert!(s.output_enabled());
    Desktop::shell_command(&mut s, "sound off");
    assert!(!s.output_enabled());
    s.mixer.levels[Source::System as usize] = 0;
    s.set_output_enabled(true);
    assert!(s.output_enabled());
}

#[cfg(feature = "system")]
#[test]
fn minimized_and_closed_video_reject_stale_requests_and_restore_only_live_playback() {
    use crate::{FrameInput, apps::Request, shell::win_key};
    let mut d = Desktop::new(crate::system::DemoSystem::boxed());
    d.settings = pcm();
    let id = d.open(AppKind::Video, None);
    let owner = win_key(id, 0);
    let frame = |d: &mut Desktop, time| {
        d.frame(&FrameInput {
            width: 1280,
            height: 800,
            scale: 1.,
            time,
            ..Default::default()
        });
    };
    frame(&mut d, 1.);
    let initial = d.audio.video.first().cloned().expect("demo audio started");
    assert_eq!(initial.0, owner);
    let late = Request::VideoAudio {
        owner,
        track: Some(AudioTrack::test_track()),
    };
    d.set_minimized(id, true);
    assert!(d.audio.video.is_empty());
    d.requests.push(late.clone());
    frame(&mut d, 1.025);
    frame(&mut d, 15.);
    assert!(d.audio.video.is_empty());
    d.set_minimized(id, false);
    frame(&mut d, 16.);
    assert_eq!(d.audio.video, [initial]);
    d.frame(&FrameInput {
        width: 1280,
        height: 800,
        scale: 1.,
        time: 16.15,
        keys: alloc::vec![crate::input::KeyEvent {
            key: crate::input::Key::Space,
            down: true,
            mods: Default::default()
        }],
        ..Default::default()
    });
    assert!(d.audio.video.is_empty());
    d.set_minimized(id, true);
    frame(&mut d, 18.);
    d.set_minimized(id, false);
    frame(&mut d, 30.);
    assert!(
        d.audio.video.is_empty(),
        "explicit pause must survive restore"
    );
    d.close(id);
    d.requests.push(late);
    frame(&mut d, 30.01);
    assert!(d.audio.video.is_empty());
}

#[cfg(feature = "system")]
#[test]
fn phone_swipe_home_and_recents_cancel_audio_without_advancing_the_hidden_movie() {
    use crate::{FrameInput, geom::Vec2, input::MouseButtons};
    for hold in [0.2, 0.8] {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.enable_phone();
        d.settings = pcm();
        let movie = d.open(AppKind::Video, None);
        let draw = |d: &mut Desktop, y, down, dt| {
            d.frame(&FrameInput {
                width: 600,
                height: 1024,
                scale: 1.,
                time: d.ui.now + dt,
                mouse: Some(Vec2::new(300., y)),
                buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
                ..Default::default()
            });
        };
        draw(&mut d, 990., false, 1.);
        draw(&mut d, 990., true, 0.1);
        assert!(!d.audio.video.is_empty());
        draw(&mut d, 720., false, hold);
        assert!(d.focused.is_none());
        assert!(d.audio.video.is_empty());
        draw(&mut d, 720., false, 12.);
        d.set_minimized(movie, false);
        draw(&mut d, 720., false, 0.1);
        assert!(!d.audio.video.is_empty());
        d.open(AppKind::Settings, None);
        draw(&mut d, 720., false, 0.2);
        assert!(d.audio.video.is_empty());
    }
}

#[cfg(feature = "system")]
#[test]
fn browser_media_uses_its_own_gain_and_revokes_stale_window_requests() {
    use crate::{
        FrameInput, apps::{AppCx, Request, video::Embedded}, geom::Rect,
        shell::{Stats, win_key}, system::NullSystem, ui::Ui,
    };

    let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
    desktop.settings = pcm();
    let id = desktop.open(AppKind::Browser,Some("orbita:help"));
    let owner = win_key(id,0);
    let input = |time:f64| FrameInput {
        width: 960,
        height: 640,
        scale: 1.,
        time,
        ..Default::default()
    };
    desktop.frame(&input(2.));
    let mut ui = Ui::new();
    let activate = |movie:&mut Embedded,ui:&mut Ui| {
        ui.begin(&input(ui.now+0.05));
        let mut requests=Vec::new();
        movie.play();
        movie.set_muted(false);
        let attached=movie.draw_attached(&mut AppCx {
            ui,sys:&mut NullSystem,settings:&mut pcm(),stats:&Stats::default(),
            requests:&mut requests,focused:true,wid:owner,
        },577,Rect::new(20.,50.,320.,180.));
        assert!(attached);
        ui.end();
        let request=requests.pop().unwrap();
        assert!(matches!(request, Request::VideoAudio {owner:id,track:Some(_)} if id==owner));
        request
    };
    let make = || {
        let mut clip=Embedded::parse(include_bytes!("../../apps/video/spiral.avi").to_vec()).unwrap();
        clip.seek(0.275);
        clip
    };
    let mut first = make();
    let mut second = make();
    let initial = activate(&mut first,&mut ui);
    let next = activate(&mut second,&mut ui);
    desktop.requests.push(initial.clone());
    desktop.requests.push(next);
    desktop.frame(&input(2.1));
    assert_eq!(desktop.audio.video.len(),2);
    assert!(desktop.audio.video.iter().all(|(_,t)|t.from_browser()));
    desktop.audio.prepare(&mut desktop.settings);
    desktop.settings.mixer.monitor();
    assert_eq!(desktop.settings.mixer.streams(Some(Source::Browser)), 2);
    assert_eq!(desktop.settings.mixer.streams(Some(Source::Video)), 0);
    first.freeze();
    desktop.audio.prepare(&mut desktop.settings);
    assert_eq!(desktop.settings.mixer.streams(Some(Source::Browser)), 1);
    assert_eq!(desktop.audio.video.len(),1);
    desktop.settings.mixer.levels[Source::Browser as usize]=128;
    let mut buffer=[255;512];
    assert!(desktop.audio.render(&mut desktop.settings,&mut buffer));
    assert!(buffer.iter().all(|&s|s==0));
    desktop.settings.mixer.levels[Source::Browser as usize]=100;
    desktop.settings.mixer.levels[Source::Video as usize]=128;
    assert!(desktop.audio.render(&mut desktop.settings,&mut buffer));
    assert!(buffer.iter().any(|&s|s!=0));
    assert!(desktop.settings.mixer.peak(Some(Source::Browser)) > 0);
    assert_eq!(desktop.settings.mixer.peak(Some(Source::Video)), 0);
    second.set_volume(0);
    assert!(desktop.audio.render(&mut desktop.settings,&mut buffer));
    assert!(buffer.iter().all(|&s|s==0));
    desktop.set_minimized(id,true);
    assert!(desktop.audio.video.is_empty());
    desktop.requests.push(initial);
    desktop.set_minimized(id,false);
    desktop.frame(&input(3.));
    assert!(desktop.audio.video.is_empty());
    let current=activate(&mut second,&mut ui);
    desktop.requests.push(current.clone());
    desktop.frame(&input(3.1));
    assert_eq!(desktop.audio.video.len(),1);
    desktop.close(id);
    assert!(desktop.audio.video.is_empty());
    desktop.requests.push(current);
    desktop.frame(&input(3.2));
    assert!(desktop.audio.video.is_empty());
}


#[cfg(feature = "system")]
#[test]
fn standalone_audio_retains_one_cursor_across_home_pause_switch_and_close() {
    use crate::{FrameInput, apps::App, shell::win_key};
    for phone in [false, true] {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        if phone { d.enable_phone(); }
        d.settings = pcm();
        let path = "/home/user/one.wav";
        let next = "/home/user/two.wav";
        let wav = include_bytes!("../../apps/video/fixtures/spiral.wav");
        d.sys.write_file(path, wav).unwrap();
        d.sys.write_file(next, wav).unwrap();
        let frame = |d: &mut Desktop, time| {
            d.frame(&FrameInput {width: 480, height: 1040, scale: 1., time, ..Default::default()});
        };
        let first = d.open(AppKind::Video, Some(path));
        frame(&mut d, 1.);
        let initial = d.audio.video.first().cloned().expect("standalone recording");
        assert_eq!(initial.0, win_key(first, 0));
        d.set_minimized(first, true);
        frame(&mut d, 1.01);
        assert_eq!(d.audio.video, [initial]);
        let toggle = |d: &mut Desktop| {
            let App::Video(v) = &mut d.windows.iter_mut().find(|w| w.id == first).unwrap().app else {panic!()};
            assert_eq!(v.playing_item().unwrap().0, "one.wav");
            v.toggle_playback();
        };
        toggle(&mut d);
        frame(&mut d, 1.02);
        assert!(d.audio.video.is_empty());
        toggle(&mut d);
        frame(&mut d, 3.02);
        let mut block = [0; 200];
        assert!(d.audio.render(&mut d.settings, &mut block));
        assert!(block.iter().any(|n| *n != 0));
        let second = d.open(AppKind::Video, Some(next));
        frame(&mut d, 3.03);
        assert_eq!(d.audio.video.len(), 1);
        assert_eq!(d.audio.video[0].0, win_key(second, 0));
        d.close(second);
        assert!(d.audio.video.is_empty());
        frame(&mut d, 3.04);
        assert!(d.audio.video.is_empty());
        toggle(&mut d);
        frame(&mut d, 4.);
        assert_eq!(d.audio.video.len(), 1);
        frame(&mut d, 5.);
        assert!(d.audio.video.is_empty(), "natural end on Home");
    }
}


#[test]
fn meter_is_post_gain_and_transient_and_does_not_change_the_mix() {
    let mut measured = Audio::default();
    let mut regular = Audio::default();
    let mut settings = pcm();
    settings.volume = 0.5;
    Desktop::shell_command(&mut settings, "mixer video 25");
    let saved = profile::encode(&settings);
    let mut other = settings;
    for sound in [&mut regular, &mut measured] {
        sound.video(1, Some(AudioTrack::test_track()));
        sound.video(2, Some(AudioTrack::test_track()));
    }
    settings.mixer.monitor();
    assert!(measured.prepare(&mut settings));
    assert!(regular.prepare(&mut other));
    let mut output = [0; 128];
    let mut reference = [0; 128];
    assert!(measured.render(&mut settings, &mut output));
    assert!(regular.render(&mut other, &mut reference));
    assert_eq!(output, reference);
    assert_eq!(settings.mixer.streams(None), 2);
    assert_eq!(settings.mixer.streams(Some(Source::Video)), 2);
    assert_eq!(settings.mixer.peak(None), 256);
    assert_eq!(settings.mixer.peak(Some(Source::Video)), 256);
    assert_eq!(settings.mixer.peak(Some(Source::Browser)), 0);
    assert_eq!(profile::encode(&settings), saved);
    settings.mixer.muted = true;
    assert!(measured.render(&mut settings, &mut output));
    assert_eq!(settings.mixer.peak(None), 0);
    assert_eq!(settings.mixer.streams(None), 2);
    measured.video(2, None);
    measured.video(1, None);
    assert!(!measured.prepare(&mut settings));
    assert_eq!(settings.mixer.streams(None), 0);
}

#[cfg(feature = "system")]
#[test]
fn recording_list_reuses_the_background_transport_and_rejects_stale_actions() {
    use crate::{FrameInput, apps::Request, shell::win_key};
    for phone in [false, true] {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        if phone { d.enable_phone(); }
        d.settings = pcm();
        let paths = ["/home/user/one.wav", "/home/user/two.wav"];
        for path in paths {
            d.sys.write_file(path, include_bytes!("../../apps/video/fixtures/spiral.wav")).unwrap();
        }
        let album = d.open(AppKind::Photos, Some("orbita:photos/audio"));
        let mut input = FrameInput {width: 480, height: 1040, scale: 1., time: 1., ..Default::default()};
        let mut tick = |d: &mut Desktop| { input.time += 0.016; d.frame(&input); };
        for _ in 0..12 { tick(&mut d); }
        let action = |d: &mut Desktop, path: &str| {
            d.requests.push(Request::PlayRecording(win_key(album, 0), path.into()));
        };
        for path in ["/home/user/missing.wav", "/home/user/../user/two.wav"] {
            action(&mut d, path);
            tick(&mut d);
        }
        assert!(d.audio.video.is_empty());
        action(&mut d, paths[0]);
        tick(&mut d);
        assert_eq!(d.focused, Some(album));
        let player = d.library_player(paths[0]).unwrap();
        assert_eq!(d.audio.video[0].0, win_key(player, 0));
        assert!(d.windows.iter().any(|w| w.id == player && w.minimized));
        // The fixture begins with 38 silent samples at 8 kHz. Inspect
        // a complete 20 ms period of interleaved stereo at 48 kHz.
        let mut mixed = [0; 1920];
        assert!(d.audio.render(&mut d.settings, &mut mixed));
        assert!(mixed.iter().any(|&x| x != 0));
        let initial = d.audio.video[0].1.clone();
        action(&mut d, paths[0]);
        tick(&mut d);
        assert!(d.audio.video.is_empty());
        action(&mut d, paths[1]);
        tick(&mut d);
        assert_eq!(d.library_player(paths[1]), Some(player));
        assert_eq!(d.audio.video.len(), 1);
        // A native source has no browser gate. Assert that the mixer
        // replaced the advanced cursor, not just the displayed title.
        assert_ne!(d.audio.video[0].1, initial);
        assert_eq!(d.audio.video[0].0, win_key(player, 0));
        let current = d.audio.video[0].1.clone();
        assert_eq!(d.open(AppKind::Video, Some(paths[1])), player);
        assert_eq!(d.audio.video[0].1, current);
        assert_eq!(d.focused, Some(player));
        d.close(player);
        d.close(album);
        action(&mut d, paths[1]);
        tick(&mut d);
        assert!(d.audio.video.is_empty());
        assert!(d.library_player(paths[1]).is_none());
    }
}

#[cfg(feature = "system")]
#[test]
fn phone_recording_row_routes_a_real_tap_without_leaving_the_library() {
    use crate::{FrameInput, geom::Vec2, input::MouseButtons};
    let mut d = Desktop::new(crate::system::DemoSystem::boxed());
    d.enable_phone();
    d.settings = pcm();
    d.settings.look.animations = false;
    let path = "/home/user/01.wav";
    d.sys.write_file(path, include_bytes!("../../apps/video/fixtures/spiral.wav")).unwrap();
    let album = d.open(AppKind::Photos, Some("orbita:photos/audio"));
    let mut input = FrameInput { width: 480, height: 1040, scale: 1., time: 1., ..Default::default() };
    let mut tick = |d: &mut Desktop, down: bool| {
        input.time += 0.02;
        input.mouse = Some(Vec2::new(443., 176.));
        input.buttons = MouseButtons(if down { MouseButtons::LEFT } else { 0 });
        d.frame(&input);
    };
    for _ in 0..28 { tick(&mut d, false); }
    assert!(d.audio.video.is_empty());
    for playing in [true, false, true] {
        tick(&mut d, true);
        tick(&mut d, false);
        tick(&mut d, false);
        assert_eq!(d.focused, Some(album));
        assert_eq!(d.audio.video.len(), usize::from(playing));
        let player = d.library_player(path).expect("visible row dispatched its scoped owner");
        assert!(d.windows.iter().any(|w| w.id == player && w.minimized));
    }
}

#[cfg(feature = "system")]
#[test]
fn library_queue_uses_the_sorted_selection_and_keyboard_without_duplicate_players() {
    use crate::{FrameInput, Key, KeyEvent, Modifiers, shell::win_key};
    for phone in [true, false] {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        if phone { d.enable_phone(); }
        d.settings = pcm();
        d.settings.look.animations = false;
        let paths = ["/home/user/01.wav", "/home/user/02.wav", "/home/user/03.wav"];
        let wav = include_bytes!("../../apps/video/fixtures/spiral.wav");
        for path in paths.into_iter().rev() {
            d.sys.write_file(path, wav).unwrap();
        }
        let album = d.open(AppKind::Photos, Some("orbita:photos/audio"));
        let mut input = FrameInput {
            width: if phone { 480 } else { 1240 },
            height: if phone { 1040 } else { 720 },
            scale: 1.,
            time: 1.,
            ..Default::default()
        };
        let mut send = |d: &mut Desktop, key: Option<Key>, ctrl| {
            input.time += 0.01;
            input.keys.clear();
            input.mods = Modifiers { ctrl, ..Default::default() };
            if let Some(key) = key {
                for down in [true, false] {
                    input.keys.push(KeyEvent { key, down, mods: input.mods });
                }
            }
            d.frame(&input);
        };
        for _ in 0..16 { send(&mut d, None, false); }
        assert_eq!(d.recording_order(album, paths[0]), paths);
        for command in [Key::Home, Key::Right, Key::Enter] {
            send(&mut d, Some(command), false);
        }
        for _ in 0..4 { send(&mut d, None, false); }
        let player = d.library_player(paths[1]).expect("selected the second recording");
        assert_eq!(d.focused, Some(player));
        send(&mut d, Some(Key::Char('q')), false);
        if phone {
            let crate::apps::App::Video(v) = &d.windows.iter().find(|w| w.id == player).unwrap().app
                else { panic!("recording window vanished") };
            assert!(d.ui.popup.is_none());
            assert_eq!(v.queue_panel_info(), Some((3, paths[1], true)));
        } else {
            let items = &d.ui.popup.as_ref().expect("playback queue").items;
            assert_eq!(items.len(), 5);
            assert_eq!(items[1].label, "02.wav");
            assert!(items[1].checked && items[3].separator && items[4].checked);
        }
        for command in [Key::Down, Key::Enter] {
            send(&mut d, Some(command), false);
        }
        send(&mut d, None, false);
        assert_eq!(d.library_player(paths[2]), Some(player));
        assert_eq!(d.audio.video.len(), 1);
        assert_eq!(d.audio.video[0].0, win_key(player, 0));
        send(&mut d, Some(Key::Space), false);
        assert!(d.audio.video.is_empty());
        for (key, index) in [(Key::Right, 0), (Key::Left, 2)] {
            send(&mut d, Some(key), true);
            send(&mut d, None, false);
            assert_eq!(d.library_player(paths[index]), Some(player));
            assert!(d.audio.video.is_empty());
        }
        send(&mut d, Some(Key::Space), false);
        assert_eq!(d.audio.video.len(), 1);
        d.close(player);
        assert!(d.audio.video.is_empty());
    }
}
