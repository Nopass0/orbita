//! Keyboard access to the actual visible screenshot notice buttons.
//!
//! A release can queue an action, but only the same fully visible button in
//! the current frame can confirm it. A scroll, pointer input, replacement,
//! another overlay or a disabled host action clears the focus and pending action.
use super::Desktop;
use crate::input::{Key, KeyEvent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action { Open, Save }
type Target = (u64, Action);

#[derive(Default)]
pub(super) struct State {
    pub(super) focused: Option<Target>,
    visible: Option<(u64, bool)>,
    armed: Option<Target>,
    pending: Option<Target>,
    tab_held: bool,
    enter_held: bool,
}

impl State {
    fn accepted(visible: Option<(u64, bool)>, (id, action): Target) -> bool {
        visible.is_some_and(|(shown, save)| shown == id && (action == Action::Open || save))
    }

    fn clear_focus(&mut self) {
        self.focused = None;
        self.armed = None;
        self.pending = None;
    }

    fn route(&mut self, active: bool, keys: &mut alloc::vec::Vec<KeyEvent>) {
        let visible = self.visible.take();
        self.pending = None;
        if !active || visible.is_none()
            || self.focused.is_some_and(|target| !Self::accepted(visible, target))
        {
            self.clear_focus();
        }
        let eligible = if active { visible } else { None };
        keys.retain(|&KeyEvent {key, down, mods}| {
            let plain = !mods.ctrl && !mods.alt && !mods.logo;
            match key {
                Key::Tab => {
                    let owned = eligible.is_some() && (plain || self.tab_held);
                    if !down { self.tab_held = false; }
                    else if !self.tab_held {
                        self.tab_held = true;
                        if plain {
                            if let Some((id, save)) = eligible {
                                let action = match self.focused.map(|(_, action)| action) {
                                    Some(Action::Open) if save => Action::Save,
                                    None if mods.shift && save => Action::Save,
                                    _ => Action::Open,
                                };
                                self.focused = Some((id, action));
                                self.armed = None;
                            }
                        }
                    }
                    !owned
                }
                Key::Enter => {
                    let owned = eligible.is_some() &&
                        (self.focused.is_some() || self.armed.is_some());
                    if down {
                        if !self.enter_held {
                            self.enter_held = true;
                            self.armed = if plain && !mods.shift { self.focused } else { None };
                        } else if !plain || mods.shift {
                            self.armed = None;
                        }
                    } else {
                        self.enter_held = false;
                        if plain && !mods.shift && self.armed.take().is_some_and(|target|
                            self.focused == Some(target) && Self::accepted(eligible, target))
                        {
                            self.pending = self.focused;
                        } else {
                            self.armed = None;
                        }
                    }
                    !owned
                }
                Key::Escape if down => { self.clear_focus(); true }
                _ => true,
            }
        });
    }

    /// Register a genuinely visible Open button from the current paint pass.
    /// Save is offered only where that distinct button is fully visible.
    pub(super) fn observe(&mut self, id: u64, save: bool) {
        if self.visible.is_none() { self.visible = Some((id, save)); }
    }

    fn finish(&mut self, active: bool) -> Option<Target> {
        if !active || self.focused.is_some_and(|target| !Self::accepted(self.visible, target)) {
            self.clear_focus();
        }
        self.pending.take().filter(|target| active && Self::accepted(self.visible, *target))
    }
}

fn active(d: &Desktop) -> bool {
    d.center_open && d.phone.is_none() && !d.launcher.open && !d.calendar
        && d.center_layout.editor.is_none() && !d.sharing.visible() && d.app_share.is_none()
        && d.ui.popup.is_none() && !d.ui.keys_taken
        && d.ui.input.buttons.0 == 0 && d.ui.input.wheel == crate::geom::Vec2::ZERO
        && !d.ui.left_pressed() && !d.ui.right_pressed()
}

/// Consume only the paired notification keys before underlying windows run.
pub(super) fn route(d: &mut Desktop) {
    let enabled = active(d);
    d.notice_keyboard.route(enabled, &mut d.ui.input.keys);
}

/// Resolve only a button actually visible and owned in this frame.
pub(super) fn finish(d: &mut Desktop) {
    let enabled = active(d);
    match d.notice_keyboard.finish(enabled) {
        Some((id, Action::Open)) if d.screenshot_notice_open
            && d.screenshot_preview_for_notice(id).is_some() => d.pending_screenshot_open = Some(id),
        Some((id, Action::Save)) if d.screenshot_notice_save
            && d.screenshot_png_for_notice(id).is_some() => d.pending_screenshot_save = Some(id),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Modifiers;
    use alloc::vec;
    fn event(key: Key, down: bool) -> KeyEvent {
        KeyEvent {key, down, mods: Modifiers::default()}
    }
    fn frame(s: &mut State, visible: Option<(u64,bool)>, events: &[KeyEvent]) -> Option<Target> {
        let mut keys = events.to_vec();
        s.route(true, &mut keys);
        if let Some((id, save)) = visible { s.observe(id, save); }
        s.finish(true)
    }
    #[test]
    fn open_and_save_are_distinct_released_once() {
        let mut s = State::default();
        let visible = Some((7,true));
        frame(&mut s, visible, &[]);
        frame(&mut s, visible, &[event(Key::Tab,true),event(Key::Tab,true)]);
        assert_eq!(s.focused,Some((7,Action::Open)));
        assert_eq!(frame(&mut s,visible,&[event(Key::Enter,true)]),None);
        assert_eq!(frame(&mut s,visible,&[event(Key::Enter,false)]),Some((7,Action::Open)));
        assert_eq!(frame(&mut s,visible,&[event(Key::Enter,false)]),None);
        frame(&mut s,visible,&[event(Key::Tab,false),event(Key::Tab,true),event(Key::Tab,false)]);
        assert_eq!(s.focused,Some((7,Action::Save)));
        let mut ctrl = event(Key::Enter,true);
        ctrl.mods.ctrl=true;
        assert_eq!(frame(&mut s,visible,&[ctrl,event(Key::Enter,true),event(Key::Enter,false)]),None);
        assert_eq!(frame(&mut s,visible,&[event(Key::Enter,true),event(Key::Enter,false)]),Some((7,Action::Save)));
    }
    #[test]
    fn replacement_clip_and_disabled_save_cannot_confirm_stale_release() {
        let mut s = State::default();
        frame(&mut s,Some((7,true)),&[]);
        frame(&mut s,Some((7,true)),&[event(Key::Tab,true),event(Key::Tab,false),event(Key::Tab,true),event(Key::Tab,false)]);
        frame(&mut s,Some((7,true)),&[event(Key::Enter,true)]);
        assert_eq!(frame(&mut s,Some((8,true)),&[event(Key::Enter,false)]),None);
        assert_eq!(s.focused,None);
        frame(&mut s,Some((8,true)),&[event(Key::Tab,true),event(Key::Tab,false),event(Key::Tab,true),event(Key::Tab,false)]);
        frame(&mut s,Some((8,true)),&[event(Key::Enter,true)]);
        assert_eq!(frame(&mut s,Some((8,false)),&[event(Key::Enter,false)]),None);
        assert_eq!(s.focused,None);
        frame(&mut s,Some((8,false)),&[event(Key::Tab,true),event(Key::Tab,false)]);
        frame(&mut s,Some((8,false)),&[event(Key::Enter,true)]);
        assert_eq!(frame(&mut s,None,&[event(Key::Enter,false)]),None);
        assert_eq!(s.focused,None);
    }
    #[test]
    fn real_desktop_frame_confirms_only_the_current_painted_button() {
        use crate::{FrameInput, screenshot::SoftwareFrame, system::DemoSystem};
        use super::super::{Notice, Status};

        let mut d=Desktop::new(DemoSystem::boxed());
        d.settings.look.animations=false;
        d.welcomed=true;
        d.center_open=true;
        d.enable_screenshot_notice_open(true);
        d.enable_screenshot_notice_save(true);
        let capture=|d:&mut Desktop, rgb| {
            let crop=SoftwareFrame::new(&[rgb],1,1,1).unwrap()
                .capture((0.0,0.0),(1.0,1.0),1.0).unwrap();
            d.ui.clipboard.set_capture_png_with_preview(&crop,(1,1)).unwrap();
            d.notify(Notice::new("Capture","PNG",Status::Success)
                .with_capture(d.ui.clipboard.capture_key().unwrap()));
            d.notices[0].id
        };
        let first=capture(&mut d,0xff123456);
        let mut input=FrameInput {width:1920,height:1080,scale:1.,time:1.,..Default::default()};
        d.frame(&input);
        assert_eq!(d.notice_keyboard.visible,Some((first,true)));
        let mut keys=|d:&mut Desktop, events:&[KeyEvent]| {
            input.time+=0.2;
            input.keys=events.to_vec();
            d.frame(&input);
        };
        keys(&mut d,&[event(Key::Tab,true),event(Key::Tab,false)]);
        assert_eq!(d.notice_keyboard.focused,Some((first,Action::Open)));
        keys(&mut d,&[event(Key::Enter,true)]);
        assert_eq!(d.take_screenshot_notice_open(),None);
        keys(&mut d,&[event(Key::Enter,false)]);
        assert_eq!(d.take_screenshot_notice_open(),Some(first));
        assert_eq!(d.take_screenshot_notice_save(),None);
        keys(&mut d,&[event(Key::Tab,true),event(Key::Tab,false),event(Key::Enter,true)]);
        assert_eq!(d.notice_keyboard.focused,Some((first,Action::Save)));
        let second=capture(&mut d,0xff654321);
        keys(&mut d,&[event(Key::Enter,false)]);
        assert_eq!(d.take_screenshot_notice_save(),None);
        assert_eq!(d.notice_keyboard.focused,None);
        assert_eq!(d.notice_keyboard.visible,Some((second,true)));
        keys(&mut d,&[event(Key::Tab,true),event(Key::Tab,false),event(Key::Tab,true),event(Key::Tab,false),event(Key::Enter,true)]);
        keys(&mut d,&[event(Key::Enter,false)]);
        assert_eq!(d.take_screenshot_notice_save(),Some(second));
        assert_eq!(d.take_screenshot_notice_open(),None);
    }

    #[test]
    fn inactive_overlay_keeps_keys_and_cancels_armed_action() {
        let mut s=State::default();
        frame(&mut s,Some((7,true)),&[]);
        frame(&mut s,Some((7,true)),&[event(Key::Tab,true),event(Key::Tab,false),event(Key::Enter,true)]);
        let mut keys=vec![event(Key::Enter,false)];
        s.route(false,&mut keys);
        assert_eq!(keys.len(),1);
        s.observe(7,true);
        assert_eq!(s.finish(false),None);
        assert_eq!(s.focused,None);
    }
}
