//! Bounded on-disk records and the only password-handling boundary.
//! Argon2id v19 uses RustCrypto's production defaults (19 MiB, t=2, p=1).
//! CRC detects damaged records. It is not a MAC or a disk encryption layer.

use alloc::{format, string::String, sync::Arc, vec::Vec};
use argon2::{Argon2, Block, Params};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

use crate::{gfx::bitmap::crc32, system::SystemPort};

const MAGIC: &[u8; 5] = b"OBAC\x01";
pub(super) const OWNER: u32 = 1000;
pub(crate) const MAX_USERS: usize = 8;
pub(crate) const TIMEOUTS: [u8; 5] = [0, 1, 5, 15, 30];
pub(super) const MAX_LOGIN: usize = 48;
const MAX_PASSWORD: usize = 128;

/// Maximum size accepted from the dedicated account record on the volume.
pub const MAX_STORE: usize = 1024;

/// Capability issued only inside the sign-in controller. It is never sent
/// over the application ABI, through shell variables, or to skin resources.
pub struct Authority(());
pub(super) fn authority() -> Authority {
    Authority(())
}

/// Distinguish disabled persistence and a new installation from I/O failure.
/// Only `Empty` and a valid empty record may initiate first-time enrollment.
pub enum Storage {
    /// This boot cannot reliably persist credentials (live mode, no disk).
    Unavailable,
    /// The file does not exist on the mounted, writable system disk.
    Empty,
    /// Exactly the recorded bytes, subject to [MAX_STORE].
    Saved(Vec<u8>),
    /// An existing record could not be read completely. Keep login closed.
    Fault,
}

/// The public part of a verified session. Only trusted ports receive this
/// event. It contains no password, salt or password verifier.
pub enum Identity<'a> {
    /// Begin or refresh a verified session with root rights revoked.
    Login {
        /// Permanent, nonzero identity used for native launches.
        uid: u32,
        /// User-facing name. Never used as a path.
        login: &'a str,
        /// Authority to manage global packages and the server.
        admin: bool,
        /// Opaque, permanent storage namespace of this account.
        home: [u8; 16],
        /// Public display names and roles for the shell.
        listing: &'a str,
    },
    /// The administrator confirmed their credentials or the grant expired.
    Elevate(bool),
    /// Sole owner explicitly disabled sign-in.
    Automatic,
}

#[derive(Default)]
pub(super) struct Secret(Zeroizing<String>, bool);

impl Secret {
    pub fn len(&self) -> usize {
        self.0.chars().count()
    }

    pub fn push(&mut self, ch: char, pin: bool) {
        if ch.is_control() || pin && !ch.is_ascii_digit() {
            return;
        }
        if self.1 || self.0.len() + ch.len_utf8() > MAX_PASSWORD || pin && self.0.len() >= 12 {
            // Never accept a silent truncation of the submitted value.
            self.1 = true;
            return;
        }
        // A fixed maximum keeps old allocations from retaining prefixes.
        if self.0.is_empty() && self.0.try_reserve_exact(MAX_PASSWORD).is_err() {
            return;
        }
        self.0.push(ch);
    }

    pub fn overflow(&self) -> bool {
        self.1
    }

    pub fn pop(&mut self) {
        self.1 = false;
        self.0.pop();
    }

    pub fn clear(&mut self) {
        self.0.zeroize();
        self.1 = false;
    }

    pub fn valid(&self, pin: bool) -> bool {
        if self.overflow() {
            return false;
        }
        if pin {
            (6..=12).contains(&self.0.len()) && self.0.bytes().all(|ch| ch.is_ascii_digit())
        } else {
            self.len() >= 8 && !self.0.trim().is_empty()
        }
    }

    pub fn matches(&self, other: &Self) -> bool {
        !self.overflow()
            && !other.overflow()
            && bool::from(self.0.as_bytes().ct_eq(other.0.as_bytes()))
    }
}

struct Candidate {
    value: Secret,
    salt: [u8; 16],
}

/// An opaque, finite Argon2id job for the platform's worker queue.
/// Cloning only shares a reference while waiting for an available worker.
#[derive(Clone)]
pub struct Task(Arc<Candidate>);

/// An opaque derived verifier. Its storage is wiped when discarded.
pub struct Answer(Zeroizing<[u8; 32]>);

impl Task {
    pub(super) fn new(value: Secret, salt: [u8; 16]) -> Self {
        Self(Arc::new(Candidate { value, salt }))
    }

    /// Run the standard password KDF using a fallible heap allocation.
    /// A failure is a failed operation, never an invitation to lower costs.
    pub fn run(self) -> Option<Answer> {
        if self.0.value.overflow() {
            return None;
        }
        let count = Params::DEFAULT.block_count();
        let mut blocks = Zeroizing::new(Vec::<Block>::new());
        blocks.try_reserve_exact(count).ok()?;
        blocks.resize(count, Block::default());
        let mut output = Zeroizing::new([0u8; 32]);
        Argon2::default()
            .hash_password_into_with_memory(
                self.0.value.0.as_bytes(),
                &self.0.salt,
                output.as_mut(),
                &mut *blocks,
            )
            .ok()?;
        Some(Answer(output))
    }
}

#[derive(Clone)]
pub(super) struct User {
    pub uid: u32,
    pub admin: bool,
    pub pin: bool,
    pub name: String,
    pub home: [u8; 16],
    pub salt: [u8; 16],
    verifier: Zeroizing<[u8; 32]>,
}

impl User {
    pub fn verifies(&self, computed: &Answer) -> bool {
        self.verifier.as_slice().ct_eq(computed.0.as_slice()).into()
    }

    pub fn is_owner(&self) -> bool {
        self.uid == OWNER
    }
}

#[derive(Clone)]
pub(super) struct Database {
    pub users: Vec<User>,
    pub minutes: u8,
    next_uid: u32,
}

impl Default for Database {
    fn default() -> Self {
        Self {
            users: Vec::new(),
            minutes: 5,
            next_uid: OWNER + 1,
        }
    }
}

/// Keep login labels safe on a compact account picker. Names are never
/// interpreted as a filesystem path, a command, HTML or a format string.
pub(super) fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, 'А'..='я' | 'ё' | 'Ё' | '.' | '-' | '_')
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_LOGIN
        && name.chars().count() <= 24
        && name.chars().next().is_some_and(char::is_alphanumeric)
        && name.chars().all(name_char)
        && !name.eq_ignore_ascii_case("root")
        && !name.eq_ignore_ascii_case("system")
}

fn fresh(sys: &dyn SystemPort) -> Option<[u8; 16]> {
    let mut value = [0u8; 16];
    (sys.random_bytes(&mut value) && value != [0; 16]).then_some(value)
}

#[derive(Clone, Copy)]
pub(super) struct Enrollment {
    pub salt: [u8; 16],
    pub home: [u8; 16],
}

impl Database {
    pub fn index(&self, name: &str) -> Option<usize> {
        let normalized = name.to_lowercase();
        self.users
            .iter()
            .position(|u| u.name.to_lowercase() == normalized)
    }

    pub fn available(&self, name: &str) -> bool {
        self.users.len() < MAX_USERS && valid_name(name) && self.index(name).is_none()
    }

    pub fn enrollment(&self, sys: &dyn SystemPort, new_account: bool) -> Option<Enrollment> {
        let salt = fresh(sys)?;
        let home = if new_account && !self.users.is_empty() {
            fresh(sys)?
        } else {
            [0; 16]
        };
        if home == salt
            || self.users.iter().any(|u| {
                u.salt == salt
                    || u.home == salt
                    || home != [0; 16] && (u.home == home || u.salt == home)
            })
        {
            return None;
        }
        Some(Enrollment { salt, home })
    }

    pub fn can_change(&self, actor: usize, target: usize) -> bool {
        self.users.get(actor).is_some_and(|a| a.admin)
            && self
                .users
                .get(target)
                .is_some_and(|t| !t.is_owner() && (actor == 0 || !t.admin))
            && actor != target
    }

    /// Form a tentative update. The controller only installs it in memory
    /// once the volume confirms the complete new record.
    pub fn enroll(
        &mut self,
        actor: usize,
        name: String,
        pin: bool,
        seed: Enrollment,
        answer: Answer,
    ) -> bool {
        let first = self.users.is_empty();
        if !self.available(&name)
            || first != (seed.home == [0; 16])
            || !first && !self.users.get(actor).is_some_and(|u| u.admin)
        {
            return false;
        }
        let uid = if first {
            OWNER
        } else {
            let Some(next) = self.next_uid.checked_add(1) else {
                return false;
            };
            self.next_uid = next;
            next - 1
        };
        self.users.push(User {
            uid,
            name,
            pin,
            admin: first,
            salt: seed.salt,
            home: seed.home,
            verifier: answer.0,
        });
        true
    }

    pub fn change_password(
        &mut self,
        actor: usize,
        pin: bool,
        seed: Enrollment,
        answer: Answer,
    ) -> bool {
        let Some(user) = self.users.get_mut(actor) else {
            return false;
        };
        user.pin = pin;
        user.salt = seed.salt;
        user.verifier = answer.0;
        true
    }

    pub fn change_role(&mut self, actor: usize, target: usize, admin: bool) -> bool {
        if actor != 0 || !self.can_change(actor, target) {
            return false;
        }
        self.users[target].admin = admin;
        true
    }

    pub fn remove(&mut self, actor: usize, target: usize) -> bool {
        if !self.can_change(actor, target) {
            return false;
        }
        self.users.remove(target);
        true
    }

    pub fn disable(&mut self, actor: usize) -> bool {
        if actor != 0 || self.users.len() != 1 {
            return false;
        }
        self.users.clear();
        true
    }

    pub fn identity(&self, sys: &mut dyn SystemPort, actor: usize) -> bool {
        let Some(active) = self.users.get(actor) else {
            return false;
        };
        let mut listing = String::new();
        for u in &self.users {
            let role = if u.is_owner() {
                "owner"
            } else if u.admin {
                "admin"
            } else {
                "user"
            };
            if !listing.is_empty() {
                listing.push('\n');
            }
            listing.push_str(&format!("{}  {}  {}", u.uid, u.name, role));
        }
        sys.account_identity(
            authority(),
            Identity::Login {
                uid: active.uid,
                login: &active.name,
                admin: active.admin,
                home: active.home,
                listing: &listing,
            },
        )
    }

    pub fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut b = Zeroizing::new(Vec::with_capacity(MAX_STORE));
        b.extend_from_slice(MAGIC);
        b.extend_from_slice(&[self.users.len() as u8, self.minutes, 0]);
        b.extend_from_slice(&self.next_uid.to_le_bytes());
        for u in &self.users {
            b.extend_from_slice(&u.uid.to_le_bytes());
            b.push(u.admin as u8 | (u.pin as u8) << 1);
            b.push(u.name.len() as u8);
            b.extend_from_slice(&u.home);
            b.extend_from_slice(&u.salt);
            b.extend_from_slice(u.verifier.as_slice());
            b.extend_from_slice(u.name.as_bytes());
        }
        let crc = crc32(&b);
        b.extend_from_slice(&crc.to_le_bytes());
        b
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        if !(16..=MAX_STORE).contains(&b.len())
            || !b.starts_with(MAGIC)
            || b[5] as usize > MAX_USERS
            || !TIMEOUTS.contains(&b[6])
            || b[7] != 0
        {
            return None;
        }
        let (data, check) = b.split_at(b.len() - 4);
        if crc32(data).to_le_bytes() != check {
            return None;
        }
        let next_uid = u32::from_le_bytes(data[8..12].try_into().ok()?);
        if next_uid <= OWNER {
            return None;
        }
        let mut db = Self {
            users: Vec::new(),
            minutes: data[6],
            next_uid,
        };
        let mut rest = &data[12..];
        for i in 0..data[5] {
            let (fixed, tail) = rest.split_at_checked(70)?;
            let uid = u32::from_le_bytes(fixed[0..4].try_into().ok()?);
            let admin = fixed[4] & 1 != 0;
            let pin = fixed[4] & 2 != 0;
            let home = fixed[6..22].try_into().ok()?;
            let salt = fixed[22..38].try_into().ok()?;
            let verifier = Zeroizing::new(fixed[38..70].try_into().ok()?);
            let (text, tail) = tail.split_at_checked(fixed[5] as usize)?;
            let name = core::str::from_utf8(text).ok()?;
            if !db.available(name)
                || fixed[4] > 3
                || salt == [0; 16]
                || salt == home
                || uid >= next_uid
                || uid < OWNER
                || (i == 0) != (uid == OWNER)
                || (i == 0) != (home == [0; 16])
                || i == 0 && !admin
                || db.users.last().is_some_and(|u| uid <= u.uid)
                || db
                    .users
                    .iter()
                    .any(|u| u.home == home || u.salt == salt || u.home == salt || u.salt == home)
            {
                return None;
            }
            db.users.push(User {
                uid,
                admin,
                pin,
                name: String::from(name),
                home,
                salt,
                verifier,
            });
            rest = tail;
        }
        rest.is_empty().then_some(db)
    }
}

/// Validate a proposed local administrator for first boot without allocating
/// a database or running the password hash. Reject characters the desktop
/// input layer would silently skip and secrets it would truncate.
pub fn accepts_owner(name: &str, value: &str, pin: bool) -> bool {
    valid_name(name) && initial_secret(value, pin).is_some()
}

fn initial_secret(value: &str, pin: bool) -> Option<Secret> {
    if value.len() > MAX_PASSWORD {
        return None;
    }
    let mut secret = Secret::default();
    for c in value.chars() {
        secret.push(c, pin);
    }
    (secret.valid(pin) && secret.0.len() == value.len()).then_some(secret)
}

/// Build a fresh local account record for the installer. Use a fresh salt
/// from a secure random source for each installation. This API grants no
/// authority to replace an existing database or unlock a running desktop.
/// Callers must erase the input buffer after use.
pub fn provision_owner(
    name: &str,
    value: &str,
    pin: bool,
    salt: [u8; 16],
) -> Option<Zeroizing<Vec<u8>>> {
    if !valid_name(name) || salt == [0; 16] {
        return None;
    }
    let secret = initial_secret(value, pin)?;
    let answer = Task::new(secret, salt).run()?;
    let mut db = Database::default();
    let seed = Enrollment { salt, home: [0; 16] };
    db.enroll(0, String::from(name), pin, seed, answer).then(|| db.encode())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(value: &str) -> Secret {
        let mut s = Secret::default();
        for c in value.chars() {
            s.push(c, false);
        }
        s
    }

    fn add(db: &mut Database, name: &str, n: u8) {
        let seed = Enrollment {
            salt: [n; 16],
            home: if db.users.is_empty() {
                [0; 16]
            } else {
                [n + 16; 16]
            },
        };
        let answer = Answer(Zeroizing::new([n; 32]));
        assert!(db.enroll(0, String::from(name), false, seed, answer));
    }

    #[test]
    fn setup_rejects_reserved_names_invalid_or_truncated_secrets_and_empty_salts() {
        for name in ["", "SYSTEM", "Root", "../a", "а б", "-owner"] {
            assert!(!accepts_owner(name, "123456", true));
        }
        for pin in ["12345", "123x456", "1234567890123", "１２３４５６", "123456\n"] {
            assert!(!accepts_owner("user", pin, true));
        }
        for password in ["short", "        ", "abcdefgh\t", &"x".repeat(MAX_PASSWORD + 1)] {
            assert!(!accepts_owner("user", password, false));
        }
        assert!(accepts_owner("Алиса", "ёж на прогулке", false));
        assert!(provision_owner("alex", "314159", true, [0; 16]).is_none());
    }

    #[test]
    fn setup_publishes_a_single_owner_verifiable_by_the_login_gate() {
        let salt = [0x5b; 16];
        let bytes = provision_owner("Alex", "314159", true, salt).unwrap();
        assert!(!bytes.windows(6).any(|w| w == b"314159"));
        let db = Database::decode(&bytes).unwrap();
        assert_eq!(db.users.len(), 1);
        let owner = &db.users[0];
        assert!(owner.admin && owner.pin && owner.is_owner());
        assert_eq!(owner.name, "Alex");
        assert_eq!(owner.salt, salt);
        assert!(owner.verifies(&Task::new(secret("314159"), salt).run().unwrap()));
        assert!(!owner.verifies(&Task::new(secret("314150"), salt).run().unwrap()));
    }

    #[test]
    fn argon2id_v19_matches_openssl_35_default_profile() {
        // Interoperability only. The plaintext and salt are public test data.
        let answer = Task::new(secret("Orbita verified profile"), *b"0123456789abcdef")
            .run()
            .unwrap();
        assert_eq!(
            *answer.0,
            [
                0xcb, 0xb5, 0x0e, 0xe1, 0xc9, 0x69, 0x56, 0x5e, 0xde, 0xe2, 0xad, 0xea, 0x71, 0xbc,
                0x77, 0x0d, 0x7d, 0xbf, 0x92, 0x54, 0x43, 0xf7, 0x00, 0xbb, 0x28, 0x29, 0x70, 0x13,
                0xb5, 0x77, 0xe1, 0x60
            ]
        );
    }

    #[test]
    fn record_validation_checks_structure_and_crc_before_use() {
        let mut db = Database::default();
        add(&mut db, "Анна", 1);
        add(&mut db, "alex", 2);
        assert!(!db.available("аННА"));
        for bad in [
            "root",
            "Root",
            "System",
            " ",
            ".test",
            "a/b",
            "user\nname",
            "a:b",
            "test\u{202e}",
        ] {
            assert!(!db.available(bad), "{bad}");
        }
        let bytes = db.encode();
        let restored = Database::decode(&bytes).unwrap();
        assert!(restored.users[1].verifies(&Answer(Zeroizing::new([2; 32]))));
        assert!(!restored.users[1].verifies(&Answer(Zeroizing::new([1; 32]))));
        for end in 0..bytes.len() {
            assert!(Database::decode(&bytes[..end]).is_none());
            let mut corrupt = bytes.clone();
            corrupt[end] ^= 1;
            assert!(Database::decode(&corrupt).is_none());
        }
        // Recompute CRC so malformed but complete records exercise the parser.
        for (index, value) in [
            (5, 255),
            (6, 23),
            (7, 2),
            (16, 0),
            (17, 240),
            (18, 2),
            (82, 0xff),
        ] {
            let mut corrupt = bytes.clone();
            corrupt[index] = value;
            let len = corrupt.len() - 4;
            let crc = crc32(&corrupt[..len]);
            corrupt[len..].copy_from_slice(&crc.to_le_bytes());
            assert!(Database::decode(&corrupt).is_none(), "{index}");
        }
        let mut full = Database::default();
        for n in 1..=MAX_USERS as u8 {
            add(&mut full, &format!("{}{}", "я".repeat(23), n), n);
        }
        assert!(Database::decode(&full.encode()).is_some());
        assert!(!full.available("extra"));
    }

    #[test]
    fn account_roles_preserve_owner_and_never_reuse_ids() {
        let mut db = Database::default();
        add(&mut db, "owner", 1);
        add(&mut db, "admin", 2);
        add(&mut db, "standard", 3);
        assert!(!db.disable(0));
        assert!(!db.change_role(1, 1, true));
        assert!(!db.change_role(1, 0, false));
        assert!(!db.change_role(0, 0, false));
        assert!(!db.remove(1, 2));
        assert!(db.change_role(0, 1, true));
        assert!(!db.remove(1, 0));
        assert!(!db.remove(1, 1));
        assert!(db.remove(1, 2));
        assert!(db.remove(0, 1));
        assert!(db.disable(0));
        let mut restored = Database::decode(&db.encode()).unwrap();
        assert!(restored.users.is_empty());
        add(&mut restored, "main", 4);
        add(&mut restored, "other", 5);
        assert_eq!(restored.users[1].uid, 1003);
    }

    #[test]
    fn input_stays_bounded_and_separates_pin_from_unicode_passwords() {
        let mut pin = Secret::default();
        for c in "12q345аб".chars() {
            pin.push(c, true);
        }
        assert_eq!(pin.len(), 5);
        assert!(!pin.valid(true));
        pin.push('9', true);
        assert!(pin.valid(true));
        for _ in 0..64 {
            pin.push('2', true);
        }
        assert_eq!(pin.len(), 12);
        assert!(!pin.valid(true));
        assert!(!secret("        ").valid(false));
        assert!(!secret("КодВход").valid(false));
        assert!(secret("КодВхода").valid(false));
        assert!(secret("КодВхода").matches(&secret("КодВхода")));
        let mut max = secret(&"ж".repeat(128));
        assert_eq!(max.len(), 64);
        assert!(max.overflow());
        assert!(!max.valid(false));
        assert!(!max.matches(&secret(&"ж".repeat(64))));
        max.pop();
        assert_eq!(max.len(), 63);
        max.clear();
        assert_eq!(max.len(), 0);
    }
}
