use super::*;
use crate::system::FileSnapshot;
use alloc::vec;
use core::cell::Cell;

#[derive(Default)]
struct Local {
    restricted: bool,
    scans: Cell<u32>,
    samples: Cell<u32>,
    previews: Cell<u32>,
    generation: u64,
    link: Option<Connection>,
    rules: Vec<String>,
}

impl Service for Local {
    fn admin(&self) -> bool {
        !self.restricted
    }
    fn current(&self) -> Option<Connection> {
        assert!(self.admin());
        self.samples.set(self.samples.get() + 1);
        self.link.clone()
    }
    fn create_folder(&mut self) -> Result<(), Problem> {
        unreachable!()
    }
    fn profiles(&self) -> Result<Vec<String>, Problem> {
        assert!(self.admin());
        self.scans.set(self.scans.get() + 1);
        Ok(vec!["Home.conf".into(), "Bad.conf".into()])
    }
    fn preview(&self, name: &str) -> Result<Profile, Problem> {
        assert!(self.admin());
        self.previews.set(self.previews.get() + 1);
        if name != "Home.conf" {
            return Err(Problem::Key);
        }
        Ok(Profile {
            name: name.into(),
            owner: Some(1000),
            rule_file: None,
            file: FileSnapshot::new(14, self.generation, 196),
            policy: Summary {
                rules: self.rules.clone(),
                address: "10.83.0.1/32".into(),
                endpoint: "192.0.2.1:51820".into(),
                routes: vec!["10.83.0.2/32".into(), "192.0.2.0/24".into()],
                dns: None,
                mtu: 1420,
                full: false,
            },
        })
    }
    fn save_rules(&mut self, selection: &Profile, rules: &[String]) -> Result<Profile, Problem> {
        if !self.admin() {
            return Err(Problem::Access);
        }
        if self.link.is_some() {
            return Err(Problem::Busy);
        }
        if &self.preview(&selection.name)? != selection {
            return Err(Problem::Changed);
        }
        if rules.iter().any(|s| s.contains("bad/")) {
            return Err(Problem::Routes);
        }
        self.rules = rules.to_vec();
        self.generation += 1;
        self.preview(&selection.name)
    }
    fn connect(&mut self, p: &Profile) -> Result<(), Problem> {
        if self.preview(&p.name)? != *p {
            return Err(Problem::Changed);
        }
        self.link = Some(Connection {
            name: p.name.clone(),
            policy: p.policy.clone(),
            state: State::Connecting,
            sent: 0,
            received: 0,
            age_ms: None,
        });
        Ok(())
    }
    fn disconnect(&mut self) -> Result<(), Problem> {
        self.link = None;
        Ok(())
    }
}

#[test]
fn status_is_rate_limited_and_an_idle_page_never_opens_a_profile() {
    let mut svc = Local::default();
    let mut panel = Panel::default();
    for frame in 0..120 {
        panel.sample(&svc, frame as f64 / 120.);
    }
    assert_eq!(
        (svc.scans.get(), svc.samples.get(), svc.previews.get()),
        (1, 3, 0)
    );
    panel.preview(&svc, usize::MAX);
    assert!(panel.profile.is_none() && panel.error.is_none());
    panel.activate(&mut svc);
    assert!(svc.link.is_none());
    panel.preview(&svc, 0);
    panel.expanded = true;
    panel.preview(&svc, 1);
    assert_eq!(panel.error, Some(Problem::Key));
    assert!(panel.policy().is_none() && !panel.expanded);
}

#[test]
fn a_changed_profile_requires_another_explicit_selection() {
    let mut svc = Local::default();
    let mut panel = Panel::default();
    panel.sample(&svc, 0.);
    panel.preview(&svc, 0);
    svc.generation += 1;
    panel.activate(&mut svc);
    assert_eq!(panel.error, Some(Problem::Changed));
    assert!(panel.policy().is_none());
    panel.activate(&mut svc);
    assert!(svc.link.is_none());
    panel.preview(&svc, 0);
    panel.activate(&mut svc);
    assert_eq!(panel.active.as_ref().unwrap().state, State::Connecting);
    assert!(panel.error.is_none());
    let height = panel.height();
    panel.expanded = true;
    assert_eq!(panel.height(), height + 56.);
    svc.link.as_mut().unwrap().state = State::Waiting;
    panel.sample(&svc, 1.);
    assert_eq!(panel.active.as_ref().unwrap().state, State::Waiting);
    panel.activate(&mut svc);
    assert!(svc.link.is_none() && panel.active.is_none());
    assert_eq!(panel.height(), height + 56. - 32.);
}

#[test]
fn losing_privileges_immediately_clears_every_detail_even_between_samples() {
    let mut svc = Local::default();
    let mut panel = Panel::default();
    panel.sample(&svc, 1.);
    panel.preview(&svc, 0);
    panel.activate(&mut svc);
    panel.sample(&svc, 2.);
    svc.restricted = true;
    panel.sample(&svc, 2.001);
    assert!(!panel.admin && !panel.checked && panel.options.is_empty());
    assert!(panel.policy().is_none() && panel.active.is_none());
    assert!(panel.profile.is_none() && panel.error.is_none());
    svc.restricted = false;
    svc.link = None;
    panel.sample(&svc, 2.004);
    assert!(panel.admin && panel.checked && panel.policy().is_none());
    assert_eq!(svc.scans.get(), 2);
}
#[test]
fn exceptions_are_explicit_atomic_and_bound_to_the_selected_generation() {
    use editor::Edit;
    let mut svc = Local::default();
    let mut panel = Panel::default();
    panel.sample(&svc, 0.);
    panel.preview(&svc, 0);
    panel.editor.open = true;
    let before = panel.height();
    panel.edit_rules(&mut svc, Edit::Preset);
    assert_eq!(svc.rules, ["direct .ru", "direct .su"]);
    assert_eq!(panel.height(), before + 88.);
    let generation = svc.generation;
    panel.edit_rules(&mut svc, Edit::Preset);
    assert_eq!(svc.generation, generation);
    panel.editor.via = 1;
    panel.editor.input = TextEdit::new("company.ru");
    panel.edit_rules(&mut svc, Edit::Add);
    assert_eq!(svc.rules[2], "vpn company.ru");
    assert!(panel.editor.input.text.is_empty());
    panel.edit_rules(&mut svc, Edit::Remove(0));
    assert_eq!(svc.rules, ["direct .su", "vpn company.ru"]);
    svc.generation += 1;
    panel.edit_rules(&mut svc, Edit::Remove(0));
    assert_eq!(panel.error, Some(Problem::Changed));
    assert!(panel.profile.is_none());
    assert!(svc.link.is_none());
    assert_eq!(svc.rules.len(), 2);
}

#[test]
fn failed_changes_keep_old_routes_and_do_not_reconfigure_an_active_link() {
    use editor::Edit;
    let mut svc = Local::default();
    let mut panel = Panel::default();
    panel.sample(&svc, 0.);
    panel.preview(&svc, 0);
    for raw in ["bad/", "fake.org # test", "", "a.ru\nvpn example.org"] {
        panel.editor.input = TextEdit::new(raw);
        panel.edit_rules(&mut svc, Edit::Add);
        assert!(panel.error.is_some());
        assert!(svc.rules.is_empty());
        assert_eq!(panel.editor.input.text, raw);
    }
    panel.editor.input = TextEdit::new("10.10.1.0/24");
    panel.edit_rules(&mut svc, Edit::Add);
    panel.activate(&mut svc);
    panel.edit_rules(&mut svc, Edit::Preset);
    assert_eq!(panel.error, Some(Problem::Busy));
    assert_eq!(svc.rules, ["direct 10.10.1.0/24"]);
    assert_eq!(svc.link.as_ref().unwrap().policy.rules, svc.rules);
}
