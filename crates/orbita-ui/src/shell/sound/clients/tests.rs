use super::*;

fn connected() -> Mixer {
    Mixer {
        pcm: true,
        ..Default::default()
    }
}

fn registered(pid: u32) -> Option<(u64, &'static str)> {
    Some((
        u64::from(pid) + 100,
        match pid {
            1 => "browser",
            2 | 3 => "video",
            4 => "telegram",
            _ => "other",
        },
    ))
}

fn run(mixer: &mut Mixer, key: &str, value: &str) -> String {
    mixer.client_command(key, value, Language::English).unwrap()
}

#[test]
fn process_levels_compose_with_master_and_only_the_owning_bus() {
    let mut m = connected();
    m.sync_clients(
        &[(1, true), (2, true), (3, true), (4, false), (5, true)],
        registered,
    );
    m.levels[Source::Video as usize] = 75;
    m.levels[Source::Browser as usize] = 36;
    assert_eq!(run(&mut m, "pid2", "40"), "pid2 video 40% · on");
    assert_eq!(m.client_gain(1, 0.5), 180_000);
    assert_eq!(m.client_gain(2, 0.5), 150_000);
    assert_eq!(m.client_gain(3, 0.5), 375_000);
    assert_eq!(m.client_gain(4, 0.5), 500_000);
    assert_eq!(m.client_gain(5, 0.5), 500_000);
    assert_eq!(m.client_gain(6, 0.5), 0);
    m.levels[Source::Video as usize] |= 128;
    assert_eq!(m.client_gain(2, 1.0), 0);
    assert_eq!(m.client_gain(3, 1.0), 0);
    assert_eq!(m.client_gain(1, 1.0), 360_000);
    assert_eq!(m.client_gain(4, 1.0), 1_000_000);
    m.muted = true;
    assert!((1..=5).all(|pid| m.client_gain(pid, 1.0) == 0));
    assert_eq!(m.streams(None), 4);
}

#[test]
fn mute_survives_a_pause_and_a_level_change_but_never_moves_to_a_reused_window() {
    let mut m = connected();
    m.sync_clients(&[(2, true), (3, true)], registered);
    run(&mut m, "pid2", "mute");
    m.sync_clients(&[(3, true)], registered);
    assert!(run(&mut m, "pid2", "30").contains("30% · muted"));
    assert_eq!(m.streams(None), 1);
    m.sync_clients(&[(3, true), (2, true)], registered);
    assert_eq!(m.client_gain(2, 1.0), 0);
    assert_eq!(m.client_gain(3, 1.0), 1_000_000);
    run(&mut m, "pid2", "unmute");
    assert_eq!(m.client_gain(2, 1.0), 300_000);
    let old = m.clients.find(2).unwrap();
    m.sync_clients(&[(2, true)], |_| Some((800, "browser")));
    old.updated(&mut m, 0);
    assert_eq!(m.client_gain(2, 1.0), 1_000_000);
    assert_eq!(m.clients().count(), 1);
    assert_eq!(m.clients.find(2).unwrap().source(), Some(Source::Browser));
    m.sync_clients(&[], |_| None);
    assert_eq!(run(&mut m, "apps", ""), "No application streams");
}

#[test]
fn owner_registration_and_metering_follow_a_live_queue() {
    let mut m = connected();
    m.sync_clients(&[(1, true)], |_| None);
    m.levels[Source::Video as usize] = 0;
    assert_eq!(m.client_gain(1, 1.0), 0);
    run(&mut m, "pid1", "90");
    m.sync_clients(&[(1, true), (4, false)], registered);
    assert_eq!(m.client_gain(1, 1.0), 900_000);
    m.monitor();
    assert!(m.monitoring_clients());
    m.observe_clients(&[(4, 0), (1, 6000)], &[-90, 50, 88, -77]);
    assert_eq!(m.peak(None), 90);
    assert_eq!(m.clients.find(1).unwrap().peak, 6000);
    m.sync_clients(&[(1, false)], registered);
    assert_eq!(m.clients.find(1).unwrap().peak, 0);
    assert_eq!(
        run(&mut m, "apps", ""),
        "pid1 browser 90% idle · pid4 telegram 100% idle"
    );
    m.set_virtio_sound(false);
    assert_eq!(m.clients().count(), 0);
    assert!(!m.monitoring_clients());
    m.sync_clients(&[(1, true)], registered);
    assert_eq!(m.streams(None), 0);
}

#[test]
fn invalid_commands_and_reset_do_not_touch_the_wrong_source() {
    let mut m = connected();
    m.sync_clients(&[(2, true)], registered);
    run(&mut m, "pid2", "mute");
    let before = m;
    for (key, value) in [
        ("apps", "mute"),
        ("pid0", "20"),
        ("pid+2", "20"),
        ("pid4294967296", "20"),
        ("pid2", "101"),
        ("pid2", "test"),
        ("pid2", "-1"),
        ("pid2", "+40"),
    ] {
        assert!(run(&mut m, key, value).starts_with("mixer apps"));
        assert_eq!(m, before);
    }
    assert_eq!(run(&mut m, "pid99", "20"), "pid99 · no stream");
    assert_eq!(run(&mut m, "pid2", "reset"), "pid2 video 100% · on");
    assert!(
        m.client_command("video", "test", Language::Russian)
            .is_none()
    );
}

#[test]
fn paused_windows_never_block_or_steal_levels_from_new_queues() {
    let mut m = connected();
    let mut queues: [_; PCM_CLIENTS] = core::array::from_fn(|i| (i as u32 + 1, true));
    m.sync_clients(&queues, registered);
    for client in m.clients.slots.into_iter().flatten() {
        client.updated(&mut m, 10);
    }
    queues[5] = (42, true);
    m.sync_clients(&queues, registered);
    assert!(m.clients.find(6).is_none());
    assert_eq!(m.streams(None), PCM_CLIENTS as u8);
    assert_eq!(m.client_gain(42, 1.0), 1_000_000);
    assert!(
        queues
            .iter()
            .filter(|q| q.0 != 42)
            .all(|q| m.client_gain(q.0, 1.0) == 100_000)
    );
}
