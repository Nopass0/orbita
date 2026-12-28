//! Determinate progress and touch callbacks execute in the same bounded
//! interpreter as clicks. A gesture may update the thumb many times, but
//! start and stop are sent once per drag. No independent UI callback runs
//! while an event is being interpreted.
use super::*;

impl Activity {
    /// Set the user-selected position. Keep `dragging` true for each drag
    /// update and false on release. For a single tap pass false once.
    /// The position is clamped to the app's current range.
    pub fn seek(&mut self, index: usize, value: u16, dragging: bool) -> Result<()> {
        let view = self.views.get(index).ok_or(Bad)?;
        if self.closed || view.kind != Widget::SeekBar || !view.interactive {
            return Err(Bad);
        }
        let id = view.object;
        let p = &self.program;
        let mut state = self.state.clone();
        let mut budget = Budget::new(&state)?;
        if !state.object(id)?.tracking {
            state.track(p, id, true, &mut budget)?;
        }
        if let Some(frame) = state.set_meter(p, id, Call::SetProgress, i32::from(value), true)? {
            state.run(p, frame, &mut budget)?;
        }
        if !dragging || !state.object(id)?.enabled {
            state.track(p, id, false, &mut budget)?;
        }
        drop(budget);
        self.publish(state)
    }
}

impl State {
    fn track(&mut self, p: &Program, id: usize, start: bool, budget: &mut Budget) -> Result<()> {
        let o = self.objects.get_mut(id).ok_or(Bad)?;
        o.tracking = start;
        if o.change_listener {
            let handlers = self.screen.seek.ok_or(Bad)?;
            let frame = Frame::new(
                p,
                handlers[if start { 0 } else { 2 }],
                &[Value::This, Value::Object(id)],
            )?;
            self.run(p, frame, budget)?;
        }
        Ok(())
    }

    pub(super) fn set_meter(
        &mut self,
        p: &Program,
        id: usize,
        op: Call,
        value: i32,
        from_user: bool,
    ) -> Result<Option<Frame>> {
        if !self.object(id)?.kind.meter() {
            return Err(Bad);
        }
        let o = &mut self.objects[id];
        let previous = i32::from(o.meter.value);
        let next = match op {
            Call::SetMaximum => {
                o.meter.maximum = u16::try_from(value.max(0)).map_err(|_| Error::Limit)?;
                previous
            }
            Call::SetProgress => value,
            Call::Increment => previous.saturating_add(value),
            _ => return Err(Bad),
        }
        .clamp(0, i32::from(o.meter.maximum));
        o.meter.value = next as u16;
        if previous == next || o.broadcasting || !o.change_listener {
            return Ok(None);
        }
        let mut frame = Frame::new(
            p,
            self.screen.seek.ok_or(Bad)?[1],
            &[
                Value::This,
                Value::Object(id),
                Value::Int(next),
                Value::Int(i32::from(from_user)),
            ],
        )?;
        o.broadcasting = true;
        frame.broadcasting = Some(id);
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LEVELS: &[u8] = include_bytes!("../../tests/levels/Levels.apk");

    #[test]
    fn android_seekbar_shares_the_drag_with_java_and_the_secondary_read_only_bar() {
        let p = crate::Package::inspect(LEVELS.to_vec()).unwrap();
        assert_eq!(p.compatible(), Ok(()));
        let mut a = p.launch().unwrap();
        assert_eq!(a.views()[0].text, "Level");
        assert_eq!(a.views()[1].text, "24");
        assert_eq!(a.views()[1].ems(), 3);
        assert_eq!(a.views()[2].progress(), Some((24, 100)));
        assert_eq!(a.views()[3].progress(), Some((24, 100)));
        assert_eq!(a.views()[4].text, "Set by the application");
        assert_eq!(a.click(2), Err(Bad));
        assert_eq!(a.seek(1, 52, false), Err(Bad));
        assert_eq!(a.seek(3, 92, false), Err(Bad));
        a.seek(2, 56, true).unwrap();
        assert_eq!(a.views()[0].text, "Adjusting");
        assert_eq!(a.views()[1].text, "56");
        assert_eq!(a.views()[4].text, "Selected on the slider");
        a.seek(2, 81, true).unwrap();
        assert_eq!(a.views()[3].progress(), Some((81, 100)));
        a.seek(2, 81, false).unwrap();
        assert_eq!(a.views()[0].text, "Level");
        a.click(6).unwrap();
        assert_eq!(a.views()[2].progress(), Some((10, 10)));
        assert_eq!(a.views()[3].progress(), Some((10, 100)));
        assert_eq!(a.views()[4].text, "Set by the application");
        a.seek(2, 100, false).unwrap();
        assert_eq!(a.views()[4].text, "Set by the application");
        a.click(5).unwrap();
        assert_eq!(a.views()[2].progress(), Some((24, 100)));
    }

    #[test]
    fn android_seekbar_rejects_a_disabled_slider_and_rolls_back_failed_nested_calls() {
        let p = crate::Package::inspect(LEVELS.to_vec()).unwrap();
        let mut a = p.launch().unwrap();
        let before = a.views().to_vec();
        let target = a.views()[2].object;
        let handler = a.state.screen.seek.unwrap()[1];
        a.program.methods[handler].as_mut().unwrap().ops.clear();
        assert!(a.seek(2, 12, false).is_err());
        assert_eq!(a.views(), before);
        assert!(!a.state.objects[target].tracking);
        a.views[2].interactive = false;
        assert_eq!(a.seek(2, 12, false), Err(Bad));
    }
}
