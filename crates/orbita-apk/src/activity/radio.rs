//! Group operations address direct, non-overlapping children in the
//! inflated Activity. No global View lookup or shell callbacks are involved.
use super::*;

impl State {
    pub(super) fn radio_parent(&self, child: usize) -> Option<usize> {
        self.objects
            .iter()
            .position(|object| object.kind == Node::RadioGroup && object.children.contains(&child))
    }

    pub(super) fn radio_selected(&self, group: usize) -> Result<i32> {
        let owner = self.object(group)?;
        if owner.kind != Node::RadioGroup {
            return Err(Bad);
        }
        let mut selected = -1;
        for &id in &owner.children {
            let child = self.object(id)?;
            if child.kind != Node::Radio || child.id < 0 {
                return Err(Bad);
            }
            if child.checked {
                if selected != -1 {
                    return Err(Bad);
                }
                selected = child.id;
            }
        }
        Ok(selected)
    }

    pub(super) fn check_radio(
        &mut self,
        p: &Program,
        group: usize,
        id: i32,
    ) -> Result<Option<Frame>> {
        if self.radio_selected(group)? == id {
            return Ok(None);
        }
        let object = self.object(group)?;
        let children = object.children.clone();
        if id != -1 && !children.iter().any(|&i| self.objects[i].id == id) {
            return Err(Bad);
        }
        let notify = object.change_listener && !object.broadcasting;
        for i in children {
            self.objects[i].checked = self.objects[i].id == id;
        }
        if !notify {
            return Ok(None);
        }
        let mut frame = Frame::new(
            p,
            self.screen.radio.ok_or(Bad)?,
            &[Value::This, Value::Object(group), Value::Int(id)],
        )?;
        self.objects[group].broadcasting = true;
        frame.broadcasting = Some(group);
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn survey() -> Activity {
        let bytes = include_bytes!("../../tests/survey/Survey.apk");
        let pkg = crate::Package::inspect(bytes.to_vec()).unwrap();
        assert_eq!(pkg.compatible(), Ok(()));
        pkg.launch().unwrap()
    }

    #[test]
    fn android_radio_selection_and_toggle_label_follow_dex_callbacks() {
        let mut a = survey();
        assert_eq!(a.views()[0].text, "Morning");
        assert_eq!(a.views()[1].text, "0");
        assert!(a.views()[2].checked && !a.views()[3].checked);
        a.click(3).unwrap();
        assert!(!a.views()[2].checked && a.views()[3].checked);
        assert_eq!(a.views()[0].text, "Evening");
        a.click(3).unwrap();
        assert!(a.views()[3].checked);
        assert_eq!(a.views()[1].text, "1");
        a.click(4).unwrap();
        assert!(a.views()[4].checked && !a.views()[5].interactive);
        assert_eq!(a.views()[4].text, "Clear disabled");
        assert_eq!(a.click(5), Err(Bad));
        a.click(4).unwrap();
        assert_eq!(a.views()[4].text, "Clear enabled");
        a.click(5).unwrap();
        assert_eq!(a.views()[0].text, "No selection");
        assert_eq!(a.views()[1].text, "2");
        assert!(!a.views()[2].checked && !a.views()[3].checked);
        a.click(6).unwrap();
        assert_eq!(a.views()[0].text, "Morning");
        assert_eq!(a.views()[1].text, "3");
    }

    #[test]
    fn android_radio_rejects_an_id_outside_the_group_and_rolls_back_failed_callbacks() {
        let mut a = survey();
        let before = a.views().to_vec();
        let group = a.state.radio_parent(before[2].object).unwrap();
        let outside = a.state.object(before[4].object).unwrap().id;
        assert!(a.state.check_radio(&a.program, group, outside).is_err());
        assert_eq!(
            a.state.radio_selected(group).unwrap(),
            a.state.object(before[2].object).unwrap().id
        );
        let handler = a.state.screen.radio.unwrap();
        a.program.methods[handler].as_mut().unwrap().ops.clear();
        assert!(a.click(3).is_err());
        assert_eq!(a.views(), before);
    }
}
