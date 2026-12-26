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
            file: FileSnapshot::new(14, self.generation, 196),
            policy: Summary {
                address: "10.83.0.1/32".into(),
                endpoint: "192.0.2.1:51820".into(),
                routes: vec!["10.83.0.2/32".into(), "192.0.2.0/24".into()],
                dns: None,
                mtu: 1420,
                full: false,
            },
        })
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
