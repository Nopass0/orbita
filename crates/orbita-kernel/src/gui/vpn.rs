//! Session and filesystem boundary for Settings. The profile source stays
//! in the current user's regular file. The renderer only sees public policy.
pub(crate) mod terminal;
use super::{KernelPort, unix_time};
use alloc::{format, string::String, vec::Vec};
use orbita_fs::{FsError, MemoryVolume};
use orbita_net::vpn::{
    Config, Error, MAX_CONFIG, MAX_RULE_BYTES, Plan, Route, Rules, State as Link,
};
use orbita_ui::system::{
    FileSnapshot,
    vpn::{self, Connection, Problem, Profile, Service, State, Summary},
};

fn problem(error: Error) -> Problem {
    match error {
        Error::Invalid | Error::Duplicate | Error::Address => Problem::Invalid,
        Error::TooLarge => Problem::Large,
        Error::Unsupported => Problem::Unsupported,
        Error::Key => Problem::Key,
        Error::Routes => Problem::Routes,
        Error::Dns => Problem::Dns,
        Error::Endpoint => Problem::Endpoint,
        Error::Mtu => Problem::Mtu,
        Error::Clock => Problem::Clock,
        Error::Random => Problem::Random,
        Error::Busy => Problem::Busy,
        Error::Offline => Problem::Offline,
        Error::InUse => Problem::Port,
    }
}

fn summary(plan: &Plan) -> Summary {
    fn cidr(r: &Route) -> String {
        format!("{}/{}", r.address.text(), r.prefix)
    }
    let (ip, port) = plan.endpoint;
    Summary {
        address: cidr(&plan.local),
        endpoint: format!("{}:{port}", ip.text()),
        dns: plan.dns.map(|ip| ip.text()),
        routes: plan.routes.iter().map(cidr).collect(),
        full: plan.full_ipv4(),
        rules: plan.rules.lines(),
        mtu: plan.mtu,
    }
}

fn folder(fs: &MemoryVolume) -> Result<bool, Problem> {
    for path in ["/home", "/home/user", vpn::DIRECTORY] {
        match fs.stat_path_nofollow(path) {
            Ok(m) if m.is_directory() => (),
            Err(FsError::NotFound) if path == vpn::DIRECTORY => return Ok(false),
            _ => return Err(Problem::File),
        }
    }
    Ok(true)
}

fn rule_path(name: &str) -> String {
    format!("{}/{name}.rules", vpn::DIRECTORY)
}

/// Never follow a link or silently ignore a rejected policy. A failure
/// to read a policy must not select the provider's default route.
fn apply_local_rules(
    fs: &MemoryVolume,
    name: &str,
    config: &mut Config,
) -> Result<Option<FileSnapshot>, Problem> {
    let meta = match fs.metadata_literal_file(&rule_path(name)) {
        Err(FsError::NotFound) => return Ok(None),
        Err(_) => return Err(Problem::File),
        Ok(m) => m,
    };
    if meta.size_bytes > MAX_RULE_BYTES as u64 {
        return Err(Problem::Large);
    }
    let bytes = fs
        .regular_file_range(meta.inode, 0, MAX_RULE_BYTES)
        .map_err(|_| Problem::File)?;
    if bytes.len() as u64 != meta.size_bytes {
        return Err(Problem::File);
    }
    let rules = core::str::from_utf8(bytes).map_err(|_| Problem::Routes)?;
    let parsed = Rules::parse(rules).map_err(|_| Problem::Rules)?;
    config.set_rules(parsed).map_err(problem)?;
    Ok(Some(FileSnapshot::new(
        meta.inode.0,
        meta.generation,
        meta.size_bytes,
    )))
}

fn replace_rules(
    fs: &mut MemoryVolume,
    owner: Option<u32>,
    selection: &Profile,
    rules: &[String],
) -> Result<Profile, Problem> {
    let (current, mut config) = load_profile(fs, owner, &selection.name)?;
    if &current != selection {
        return Err(Problem::Changed);
    }
    let mut text = String::new();
    for line in rules {
        if line.is_empty() || line.contains(['\r', '\n', '#']) {
            return Err(Problem::Routes);
        }
        if line.len() >= MAX_RULE_BYTES - text.len() {
            return Err(Problem::Large);
        }
        text.push_str(line);
        text.push('\n');
    }
    let parsed = Rules::parse(&text).map_err(|_| Problem::Rules)?;
    if parsed.len() != rules.len() {
        return Err(Problem::Routes);
    }
    config.set_rules(parsed).map_err(problem)?;
    // IDNA can make a canonical form longer. Preserve the bounded original
    // if rewriting it in the display form could exceed the disk limit.
    fs.replace_file_path(&rule_path(&current.name), text.as_bytes())
        .map_err(|_| Problem::File)?;
    load_profile(fs, owner, &current.name).map(|(profile, _)| profile)
}

fn load_profile(
    fs: &MemoryVolume,
    owner: Option<u32>,
    name: &str,
) -> Result<(Profile, Config), Problem> {
    if !vpn::profile_name(name) {
        return Err(Problem::File);
    }
    let path = format!("{}/{name}", vpn::DIRECTORY);
    let meta = fs.metadata_literal_file(&path).map_err(|_| Problem::File)?;
    if meta.size_bytes > MAX_CONFIG as u64 {
        return Err(Problem::Large);
    }
    let bytes = fs
        .regular_file_range(meta.inode, 0, MAX_CONFIG)
        .map_err(|_| Problem::File)?;
    if bytes.len() as u64 != meta.size_bytes {
        return Err(Problem::File);
    }
    let mut config = Config::parse(bytes).map_err(problem)?;
    let rule_file = apply_local_rules(fs, name, &mut config)?;
    let profile = Profile {
        name: name.into(),
        owner,
        file: FileSnapshot::new(meta.inode.0, meta.generation, meta.size_bytes),
        rule_file,
        policy: summary(config.plan()),
    };
    Ok((profile, config))
}

fn profile_list(fs: &MemoryVolume) -> Result<Vec<String>, Problem> {
    if !folder(fs)? {
        return Ok(Vec::new());
    }
    let mut names: Vec<_> = fs
        .list_path(vpn::DIRECTORY)
        .map_err(|_| Problem::File)?
        .entries
        .into_iter()
        .filter(|e| e.metadata.is_file() && vpn::profile_name(&e.name))
        .map(|e| e.name)
        .collect();
    names.sort_unstable();
    Ok(names)
}

impl KernelPort {
    fn load_vpn(&self, name: &str) -> Result<(Profile, Config), Problem> {
        if !self.admin() {
            return Err(Problem::Access);
        }
        // SAFETY: only the GUI thread owns the current session and volume
        // here. The read-only slice does not escape this synchronous call.
        let (fs, owner) = unsafe { (&*self.k.fs, (*self.k.env).login_uid()) };
        load_profile(fs, owner, name)
    }

    pub(super) fn forget_vpn(&mut self) {
        // SAFETY: no active references into the network stack during an
        // account transition or a Settings action.
        unsafe {
            (*self.k.net).vpn_disconnect();
        }
        self.vpn_name = None;
    }
}

fn connection_state(state: Link) -> State {
    match state {
        Link::Connected => State::Connected,
        Link::Connecting => State::Connecting,
        Link::Waiting => State::Waiting,
        Link::Blocked => State::Blocked,
    }
}

impl Service for KernelPort {
    fn admin(&self) -> bool {
        // SAFETY: no shell evaluation runs during an interactive action.
        unsafe { (*self.k.env).can_administer() }
    }

    fn state(&self) -> Option<State> {
        if !self.admin() {
            return None;
        }
        // SAFETY: the GUI poll holds exclusive access to the network stack.
        unsafe { (*self.k.net).vpn_state() }.map(connection_state)
    }

    fn current(&self) -> Option<Connection> {
        if !self.admin() {
            return None;
        }
        // SAFETY: a single GUI poll owns this stack, no reference escapes.
        let status = unsafe { (*self.k.net).vpn_status() }?;
        Some(Connection {
            state: connection_state(status.state),
            name: self.vpn_name.clone().unwrap_or_else(|| "wg0".into()),
            policy: summary(&status.plan),
            sent: status.sent,
            received: status.received,
            age_ms: status.handshake_age_ms,
        })
    }

    fn create_folder(&mut self) -> Result<(), Problem> {
        if !self.admin() {
            return Err(Problem::Access);
        }
        // SAFETY: directory creation happens on the session thread only.
        let fs = unsafe { &mut *self.k.fs };
        if !folder(fs)? {
            fs.create_dir_all(vpn::DIRECTORY)
                .map_err(|_| Problem::File)?;
        }
        Ok(())
    }

    fn profiles(&self) -> Result<Vec<String>, Problem> {
        if !self.admin() {
            return Err(Problem::Access);
        }
        // SAFETY: read-only metadata snapshot between filesystem operations.
        let fs = unsafe { &*self.k.fs };
        profile_list(fs)
    }

    fn preview(&self, name: &str) -> Result<Profile, Problem> {
        self.load_vpn(name).map(|(profile, _)| profile)
    }

    fn save_rules(&mut self, selection: &Profile, rules: &[String]) -> Result<Profile, Problem> {
        if !self.admin() {
            return Err(Problem::Access);
        }
        if self.state().is_some() {
            return Err(Problem::Busy);
        }
        // SAFETY: this session owns the volume for the duration of the
        // synchronous Settings action. No references cross the UI boundary.
        let (fs, owner) = unsafe { (&mut *self.k.fs, (*self.k.env).login_uid()) };
        replace_rules(fs, owner, selection, rules)
    }

    fn connect(&mut self, selection: &Profile) -> Result<(), Problem> {
        let (current, config) = self.load_vpn(&selection.name)?;
        if &current != selection {
            return Err(Problem::Changed);
        }
        let utc = unix_time().ok_or(Problem::Clock)?;
        // SAFETY: the foreground action transfers the parsed profile to
        // the sole stack owner. No other code can poll the NIC concurrently.
        unsafe { (*self.k.net).vpn_connect(config, utc) }.map_err(problem)?;
        self.vpn_name = Some(current.name);
        Ok(())
    }

    fn disconnect(&mut self) -> Result<(), Problem> {
        if !self.admin() {
            return Err(Problem::Access);
        }
        self.forget_vpn();
        Ok(())
    }
}
