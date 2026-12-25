use super::*;
use crate::{
    apps::video::Movie,
    input::{FrameInput, KeyEvent, MouseButtons},
};
use alloc::{borrow::Cow, format, vec};

struct Rig {
    ui: Ui,
    p: Player,
    q: Queue,
    sheet: Box<Sheet>,
    body: Rect,
    now: f64,
}

impl Rig {
    fn new(n: usize, w: f32, h: f32, animated: bool) -> Self {
        let mut ui = Ui::new();
        ui.touch = true;
        ui.look.animations = animated;
        let mut q = Queue::from_paths((0..n).map(|i| format!("/m/{i}.wav")).collect(), "/m/1.wav");
        let p = Player::new(
            Movie::parse(Cow::Borrowed(include_bytes!("../../fixtures/spiral.wav"))).unwrap(),
        );
        ui.begin(&FrameInput {
            width: w as u32,
            height: h as u32,
            scale: 1.,
            ..Default::default()
        });
        assert!(q.show_panel(&mut ui, 12, Rect::new(0., 0., w, h)));
        let sheet = q.sheet.take().unwrap();
        ui.end();
        let mut r = Self {
            ui,
            p,
            q,
            sheet,
            body: Rect::new(0., 0., w, h),
            now: 0.,
        };
        r.frame(None, false, None);
        r
    }
    fn frame(&mut self, point: Option<Vec2>, down: bool, key: Option<Key>) -> bool {
        self.send(point, down, key, false, "")
    }
    fn send(
        &mut self,
        point: Option<Vec2>,
        down: bool,
        key: Option<Key>,
        ctrl: bool,
        text: &str,
    ) -> bool {
        self.now += 0.05;
        let mut input = FrameInput {
            width: self.body.w as u32,
            height: self.body.h as u32,
            scale: 1.,
            time: self.now,
            text: text.into(),
            mouse: point,
            buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
            ..Default::default()
        };
        input.mods.ctrl = ctrl;
        if let Some(key) = key {
            input.keys = vec![KeyEvent {
                key,
                down: true,
                mods: input.mods,
            }];
        }
        self.ui.begin(&input);
        let visible = self.sheet.frame(
            &mut self.ui,
            12,
            &mut self.q,
            &mut self.p,
            self.body,
            true,
            Language::English,
        );
        self.ui.end();
        visible
    }
    fn layout(&self) -> Layout {
        self.sheet.layout(self.body, self.ui.views.video, &self.q)
    }

    fn desktop(&mut self) {
        self.ui.touch = false;
        assert!(self.q.show_panel(&mut self.ui, 12, self.body));
        self.sheet = self.q.sheet.take().unwrap();
        self.frame(None, false, None);
    }

    fn drag(&mut self, from: Vec2, to: Vec2) {
        self.frame(Some(from), true, None);
        self.frame(Some(to), true, None);
        self.frame(Some(to), false, None);
    }
}

#[test]
fn touch_reorder_removal_and_autoplay_toggle_only_change_the_queue() {
    let mut r = Rig::new(5, 480., 960., false);
    assert_eq!(r.sheet.open, 1.);
    let g = r.layout();
    let right = g.rows.right() - 13.;
    let from = Vec2::new(right, g.rect(1., 0.).center().y);
    let to = Vec2::new(right, g.rect(3., 0.).center().y);
    r.drag(from, to);
    assert_eq!(r.q.index, 3);
    assert_eq!(r.q.paths[3], "/m/1.wav");
    let at = g.rect(0., 0.).center();
    r.drag(at, at.sub(Vec2::new(115., 0.)));
    assert_eq!(r.sheet.reveal, Some(0));
    let remove = Vec2::new(right, at.y);
    r.drag(remove, remove);
    assert_eq!(r.q.paths.len(), 4);
    assert_eq!(r.q.index, 2);
    let button = r.layout().footer.center();
    r.drag(button, button);
    assert!(!r.q.continue_playing);
    assert!(!r.q.loading() && !r.sheet.closed);
}

#[test]
fn down_then_enter_selects_a_track_and_closes_the_panel() {
    let mut r = Rig::new(5, 390., 812., false);
    r.frame(None, false, Some(Key::Down));
    assert_eq!(r.sheet.focus, 2);
    r.frame(None, false, Some(Key::Enter));
    assert!(r.q.loading() && r.p.playing);
    assert_eq!(r.q.cursor(), 2);
    assert!(!r.frame(None, false, None));
}

#[test]
fn rotating_to_landscape_keeps_rows_and_foreground_controls_inside_the_panel() {
    let mut r = Rig::new(96, 480., 960., true);
    assert!(r.sheet.open > 0. && r.sheet.open < 1.);
    for _ in 0..8 {
        r.frame(None, false, None);
    }
    r.body = Rect::new(0., 0., 1040., 440.);
    r.frame(None, false, Some(Key::End));
    let g = r.layout();
    assert_eq!(r.sheet.focus, 95);
    assert!(g.rect(95., r.sheet.scroll).bottom() <= g.rows.bottom() + 0.01);
    assert!(g.buttons.iter().all(|b| g.panel.contains(b.center())));
    let at = Vec2::new(g.panel.center().x, g.panel.y + 8.);
    r.drag(at, at.add(Vec2::new(0., g.panel.h * 0.5)));
    assert!(r.sheet.closed);
    for _ in 0..8 {
        r.frame(None, false, None);
    }
    assert!(!r.frame(None, false, None));
}

#[test]
fn old_layouts_work_and_queue_overrides_stay_bounded() {
    const HTML: &str = include_str!("../../../../../../../assets/apps/video/v1/layout.html");
    const CSS: &str = include_str!("../../../../../../../assets/apps/video/v1/style.css");
    let (prefix, _) = HTML.split_once("<nav id=\"video-queue-sheet\">").unwrap();
    let legacy = format!("{prefix}</main>");
    let old = CSS
        .lines()
        .filter(|s| !s.contains("--queue-"))
        .collect::<alloc::vec::Vec<_>>()
        .join("\n");
    let defaults = Design::parse(&legacy, &old).unwrap();
    assert!(defaults.sheet_actions.iter().eq([0, 1, 2]));
    assert!(defaults.queue_sheet && defaults.queue_row == 68.);
    let custom = format!(
        "{prefix}<nav id=\"video-queue-sheet\"><button data-action=\"close\"></button><button data-action=\"play\"></button></nav></main>"
    );
    let menu = Design::parse(
        &custom,
        &CSS.replace("queue-view: sheet", "queue-view: menu"),
    )
    .unwrap();
    assert!(menu.sheet_actions.iter().eq([2, 0]));
    assert!(!menu.queue_sheet);
    assert!(Design::parse(&custom.replace("\"close\"", "\"edit\""), CSS).is_err());
    assert!(Design::parse(HTML, &CSS.replace("queue-height: 78%", "queue-height: 1%")).is_err());
}

#[test]
fn landscape_opens_on_whole_rows_and_reveals_focus_after_rotation() {
    let mut r = Rig::new(7, 480., 936., false);
    r.sheet.focus = 4;
    for (w, h) in [(1040., 376.), (860., 340.), (480., 936.)] {
        r.body = Rect::new(0., 0., w, h);
        r.frame(None, false, None);
        let g = r.layout();
        assert!(g.row >= 56. && g.panel.h <= h);
        assert_eq!(g.rows.h, g.fraction() as f32 * g.row);
        let active = g.rect(4., r.sheet.scroll);
        assert!(active.y >= g.rows.y && active.bottom() <= g.rows.bottom());
        assert_eq!((active.y - g.rows.y) % g.row, 0.);
    }
}

#[test]
fn desktop_search_keeps_original_row_identity_and_rejects_a_large_paste() {
    let mut r = Rig::new(16, 810., 466., false);
    r.q.paths[12] = "/m/Рассвет.wav".into();
    r.desktop();
    let g = r.layout();
    assert!(g.search.w > 240. && g.search.bottom() < g.rows.y);
    assert!(g.panel.x > 300.);
    r.send(None, false, Some(Key::Char('f')), true, "");
    r.send(None, false, None, false, "раССВ");
    assert_eq!(r.sheet.length(&r.q), 1);
    assert_eq!(r.sheet.source(0), Some(12));
    r.send(None, false, None, false, &"z".repeat(300));
    assert_eq!(r.sheet.source(0), Some(12));
    let before = r.q.paths.clone();
    r.frame(None, false, Some(Key::Down));
    r.send(None, false, Some(Key::Up), true, "");
    assert_eq!(r.q.paths, before);
    r.frame(None, false, Some(Key::Enter));
    assert!(r.sheet.closed);
    assert_eq!(r.q.cursor(), 12);
}

#[test]
fn desktop_empty_search_never_plays_or_deletes_an_unrelated_recording() {
    let mut r = Rig::new(9, 744., 408., false);
    r.desktop();
    r.send(None, false, Some(Key::Tab), false, "");
    r.send(None, false, None, false, "unknown");
    assert_eq!(r.sheet.length(&r.q), 0);
    r.frame(None, false, Some(Key::End));
    r.frame(None, false, Some(Key::Enter));
    r.frame(None, false, Some(Key::Delete));
    assert_eq!(r.q.paths.len(), 9);
    assert_eq!(r.q.cursor(), 1);
    assert!(!r.sheet.closed);
    r.send(None, false, Some(Key::Char('f')), true, "");
    r.frame(None, false, Some(Key::Escape));
    assert_eq!(r.sheet.length(&r.q), 9);
    r.frame(None, false, Some(Key::Tab));
    r.send(None, false, Some(Key::Down), true, "");
    assert_eq!(r.q.cursor(), 2);
    assert_eq!(r.q.paths[2], "/m/1.wav");
}

#[test]
fn desktop_drag_and_compact_menu_are_independent_of_mobile_sheet() {
    let mut r = Rig::new(12, 760., 465., false);
    r.ui.touch = false;
    assert!(!r.q.show_panel(&mut r.ui, 12, Rect::new(0., 0., 412., 300.)));
    r.desktop();
    let g = r.layout();
    let x = g.rows.right() - 11.;
    r.drag(
        Vec2::new(x, g.rect(1., 0.).center().y),
        Vec2::new(x, g.rect(2., 0.).center().y),
    );
    assert_eq!(r.q.index, 2);
    let mut short = Rig::new(3, 760., 465., false);
    short.ui.touch = false;
    assert!(!short.q.show_panel(&mut short.ui, 12, short.body));
}
