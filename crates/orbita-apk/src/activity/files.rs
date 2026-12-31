//! A bounded Android-private directory tree. Untrusted strings never name
//! native files and stream handles are valid only in one DEX event.
use super::*;
use crate::dex::{Fault, FileOp, Flavor};
use alloc::format;
mod keys;
pub(super) use keys::FileKey;
pub(crate) mod tree;
use tree::{Node as Entry, Tree};

// Neither virtual root belongs to the writable private tree.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Location {
    Data,
    Source,
    Stored(Path),
}

const PREFIX: &str = "/data/user/0/";
const APPS: &str = "/data/app/";

pub(super) fn source_path(package: &str) -> Result<String> {
    if !crate::valid_id(package) {
        return Err(Bad);
    }
    Ok(format!("{APPS}{package}/base.apk"))
}

impl Program {
    fn source_bytes<T>(&self, read: impl FnOnce(&[u8]) -> T) -> Option<T> {
        #[cfg(feature = "storage")]
        {
            self.source.as_ref()?.with_bytes(read).ok()
        }
        #[cfg(not(feature = "storage"))]
        {
            let _ = read;
            None
        }
    }

    pub(super) fn code_path(&self) -> Result<Option<String>> {
        self.source_bytes(|_| source_path(&self.package_name))
            .transpose()
    }
}

pub(super) fn data_dir(package: &str) -> Result<String> {
    if !crate::valid_id(package) {
        return Err(Bad);
    }
    Ok(format!("{PREFIX}{package}"))
}

// The same two private roots back Context's directory names during
// early provider initialization and regular post-attach file operations.
#[cfg(all(feature = "stream-launch", any(test, feature = "startup-probe")))]
pub(super) fn private_root(package: &str, cache: bool) -> Result<String> {
    if !crate::valid_id(package) {
        return Err(Bad);
    }
    Ok(Path::root(cache).display(package))
}

impl Location {
    fn parse(package: &str, path: &str) -> Result<Self> {
        if let Some(rest) = path.strip_prefix(APPS) {
            return if crate::valid_id(package) && rest.strip_prefix(package) == Some("/base.apk") {
                Ok(Self::Source)
            } else {
                Err(Error::Framework)
            };
        }
        let tail = path
            .strip_prefix(PREFIX)
            .and_then(|s| s.strip_prefix(package))
            .filter(|_| crate::valid_id(package))
            .ok_or(Error::Framework)?;
        if tail.is_empty() {
            return Ok(Self::Data);
        }
        Self::Data.child(tail.strip_prefix('/').ok_or(Error::Framework)?)
    }

    fn child(&self, name: &str) -> Result<Self> {
        if self == &Self::Source {
            return Err(Error::Framework);
        }
        if let Self::Stored(path) = self {
            return Ok(Self::Stored(path.child(name)?));
        }
        let (kind, rest) = name
            .split_once('/')
            .map_or((name, None), |(k, v)| (k, Some(v)));
        let root = Path::root(match kind {
            "files" => false,
            "cache" => true,
            _ => return Err(Error::Framework),
        });
        Ok(Self::Stored(if let Some(child) = rest {
            root.child(child)?
        } else {
            root
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Path {
    cache: bool,
    name: String,
}
impl Path {
    fn root(cache: bool) -> Self {
        Self {
            cache,
            name: String::new(),
        }
    }
    fn child(&self, name: &str) -> Result<Self> {
        if !tree::valid(name) {
            return Err(Error::Framework);
        }
        let name = if self.name.is_empty() {
            name.into()
        } else {
            format!("{}/{name}", self.name)
        };
        if !tree::valid(&name) {
            return Err(Error::Limit);
        }
        Ok(Self {
            cache: self.cache,
            name,
        })
    }
    fn root_name(&self) -> &'static str {
        if self.cache { "cache" } else { "files" }
    }
    fn display(&self, package: &str) -> String {
        let mut text = format!("{PREFIX}{package}/{}", self.root_name());
        if !self.name.is_empty() {
            text.push('/');
            text.push_str(&self.name);
        }
        text
    }
    fn leaf(&self) -> Result<&str> {
        if self.name.is_empty() {
            Ok(self.root_name())
        } else {
            self.name.rsplit('/').next().ok_or(Bad)
        }
    }
    fn entries<'a>(&self, prefs: &'a Preferences) -> &'a Tree {
        if self.cache {
            &prefs.cache
        } else {
            &prefs.files
        }
    }
    fn entries_mut<'a>(&self, prefs: &'a mut Preferences) -> &'a mut Tree {
        if self.cache {
            &mut prefs.cache
        } else {
            &mut prefs.files
        }
    }
    // Compare path components, keeping "a" independent of "ab".
    fn includes(&self, name: &str) -> bool {
        name == self.name || tree::descendant(&self.name, name)
    }
    fn publish(&self, prefs: &mut Preferences, data: Arc<Vec<u8>>) -> Result<()> {
        let t = self.entries_mut(prefs);
        if self.name.is_empty()
            || matches!(t.get(&self.name), Some(Entry::Directory))
            || !tree::directory(t, tree::parent(&self.name))
        {
            return Err(Error::Storage);
        }
        let mut next = t.clone();
        next.insert(self.name.clone(), Entry::File(data));
        tree::size(&next)?;
        *t = next;
        prefs.dirty |= !self.cache;
        Ok(())
    }
}

enum Input {
    Private(Arc<Vec<u8>>),
    Source,
}

impl Input {
    // No reference to a backing allocation crosses the service boundary.
    // A source stream retains only its cursor between calls.
    fn with_bytes<T>(
        &self,
        p: &Program,
        read: impl FnOnce(&[u8]) -> T,
    ) -> core::result::Result<T, Failure> {
        match self {
            Self::Private(bytes) => Ok(read(bytes)),
            Self::Source => p.source_bytes(read).ok_or(Failure::Checked(Fault::Io)),
        }
    }
}

enum Handle {
    Empty(Flavor),
    File(Location),
    Listing(Vec<Path>),
    Reader(Input, usize),
    Writer(Path, Arc<Vec<u8>>),
    Closed(Flavor),
}

#[derive(Default)]
pub(super) struct Handles(Vec<Handle>);

impl Handles {
    fn push(&mut self, item: Handle) -> Result<Value> {
        if self.0.len() >= 32 {
            return Err(Error::Budget);
        }
        self.0.push(item);
        Ok(Value::Private((self.0.len() - 1) as u8))
    }
    pub(super) fn allocate(&mut self, kind: Flavor) -> Result<Value> {
        self.push(Handle::Empty(kind))
    }
    fn slot(&mut self, v: Value) -> Result<&mut Handle> {
        let Value::Private(id) = v else {
            return Err(Bad);
        };
        self.0.get_mut(usize::from(id)).ok_or(Bad)
    }
    fn init(&mut self, v: Value, kind: Flavor, item: Handle) -> Result<()> {
        let h = self.slot(v)?;
        if !matches!(h,Handle::Empty(k) if *k == kind) {
            return Err(Bad);
        }
        *h = item;
        Ok(())
    }
    fn is_data(&self, v: Value) -> bool {
        matches!(v, Value::Private(i) if matches!(self.0.get(usize::from(i)), Some(Handle::File(Location::Data))))
    }
    fn is_source(&self, v: Value) -> bool {
        matches!(v, Value::Private(i) if matches!(self.0.get(usize::from(i)), Some(Handle::File(Location::Source))))
    }
    fn is_source_reader(&self, v: Value) -> bool {
        matches!(v, Value::Private(i) if matches!(self.0.get(usize::from(i)), Some(Handle::Reader(Input::Source, _))))
    }
    fn is_virtual(&self, v: Value) -> bool {
        self.is_data(v) || self.is_source(v)
    }
    fn file(&self, v: Value) -> Result<&Path> {
        match v {
            Value::Private(id) => match self.0.get(usize::from(id)) {
                Some(Handle::File(Location::Stored(path))) => Ok(path),
                _ => Err(Bad),
            },
            Value::ListedFile(list, item) => match self.0.get(usize::from(list)) {
                Some(Handle::Listing(paths)) => paths.get(usize::from(item)).ok_or(Bad),
                _ => Err(Bad),
            },
            _ => Err(Bad),
        }
    }
    pub(super) fn finish(&mut self, prefs: &mut Preferences) -> Result<()> {
        // A Java event cannot retain streams. Finalize an implicitly closed
        // output only when all DEX instructions completed successfully.
        for h in &mut self.0 {
            if let Handle::Writer(path, data) = h {
                path.publish(prefs, data.clone())?;
                *h = Handle::Closed(Flavor::Output);
            }
        }
        Ok(())
    }
    fn writing_under(&self, path: &Path) -> bool {
        self.0.iter().any(|h| {
            matches!(h,Handle::Writer(p,_) if
            p.cache == path.cache && path.includes(&p.name))
        })
    }

    // The original trees and open readers remain intact until the new
    // destination, every parent link, depth and the full byte cost pass.
    fn rename(&self, prefs: &mut Preferences, from: &Path, to: &Path) -> bool {
        let source = from.entries(prefs);
        let Some(node) = source.get(&from.name) else {
            return false;
        };
        if to.name.is_empty() || self.writing_under(from) || self.writing_under(to) {
            return false;
        }
        if from == to {
            return true;
        }
        let same_area = from.cache == to.cache;
        let target = to.entries(prefs);
        if same_area && from.includes(&to.name) || !tree::directory(target, tree::parent(&to.name))
        {
            return false;
        }
        match (node, target.get(&to.name)) {
            (_, None) | (Entry::File(_), Some(Entry::File(_))) => {}
            (Entry::Directory, Some(Entry::Directory))
                if !target.keys().any(|name| tree::parent(name) == to.name) => {}
            _ => return false,
        }
        let mut next = target.clone();
        if same_area {
            next.retain(|name, _| !from.includes(name));
        }
        next.remove(&to.name);
        for (name, entry) in source {
            if from.includes(name) {
                let dest = format!("{}{}", to.name, &name[from.name.len()..]);
                if next.insert(dest, entry.clone()).is_some() {
                    return false;
                }
            }
        }
        if tree::size(&next).is_err() {
            return false;
        }
        if !same_area {
            from.entries_mut(prefs)
                .retain(|name, _| !from.includes(name));
        }
        *to.entries_mut(prefs) = next;
        prefs.dirty |= !from.cache || !to.cache;
        true
    }

    fn writing(&self, path: &Path) -> bool {
        self.0
            .iter()
            .any(|h| matches!(h,Handle::Writer(p,_) if p==path))
    }
}

#[derive(Debug)]
pub(super) enum Failure {
    Checked(Fault),
    Runtime(Error),
}
impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Self::Runtime(e)
    }
}

impl Budget {
    pub(super) fn directory_at(&self, slot: u8, index: Value) -> Result<Value> {
        let item = usize::try_from(index.int()?).map_err(|_| Bad)?;
        self.arrays
            .get(usize::from(slot))
            .and_then(|list| list.get(item))
            .copied()
            .ok_or(Bad)
    }
}

impl State {
    fn private_path(&self, p: &Program, arg: Value, b: &mut Budget) -> Result<Location> {
        if b.files.is_source(arg) {
            return Ok(Location::Source);
        }
        if b.files.is_data(arg) {
            return Ok(Location::Data);
        }
        if let Value::Private(_) | Value::ListedFile(..) = arg {
            return Ok(Location::Stored(b.files.file(arg)?.clone()));
        }
        let s = arg.string_ref(p, self)?;
        b.charge(s.len())?;
        Location::parse(&p.package_name, &s)
    }

    // The framework passes the base Context to attachBaseContext only.
    // It becomes usable after the verified super call and cannot reach an
    // Activity, an output stream, mutation or package-list operations.
    pub(super) fn local_context(&self, p: &Program, actor: Value) -> bool {
        match actor {
            Value::This => true,
            Value::Application => self.application_bound,
            Value::BaseContext => {
                p.application.as_ref().is_some_and(|a| a.attach.is_some())
                    && self.application_bound
                    && !self.attached
                    && !self.initialized
                    && !self.created
            }
            _ => false,
        }
    }

    pub(super) fn file_call(
        &mut self,
        p: &Program,
        op: FileOp,
        args: &[Value],
        b: &mut Budget,
    ) -> core::result::Result<Option<Value>, Failure> {
        use FileOp::*;
        use Handle::{Closed, File, Reader, Writer};
        use Value::Int;
        let arg = |i| args.get(i).copied().ok_or(Bad);
        let first = arg(0)?;
        // An APK source is independently pinned. Never tie access to its
        // signed bytes to another window saving its own private record.
        // Constructors check the destination once the path is resolved.
        if !matches!(op, CodePath | Init | StartInput | CloseInput)
            && !b.files.is_source(first)
            && !b.files.is_source_reader(first)
            && let Err(error) = self.preferences.check_private()
        {
            return Err(match op {
                Read | ReadBlock | Available => Failure::Checked(Fault::Io),
                OpenInput | OpenOutput | StartOutput => Failure::Checked(Fault::Missing),
                _ => error.into(),
            });
        }
        let answer = match op {
            CodePath if self.local_context(p, first) => {
                if let Some(path) = p.code_path()? {
                    b.charge(path.len())?;
                    self.keep_text(&path, &mut b.live)?
                } else {
                    Int(0)
                }
            }
            DataDir if self.local_context(p, first) && crate::valid_id(&p.package_name) => {
                b.files.push(File(Location::Data))?
            }
            Files | Cache if self.local_context(p, first) => b
                .files
                .push(File(Location::Stored(Path::root(op == Cache))))?,
            ContextList if self.local_context(p, first) => {
                self.directory_list(&Path::root(false), false, b)?
            }
            List | ListFiles if b.files.is_source(first) => Int(0),
            List | ListFiles if b.files.is_data(first) => {
                // Only these two roots have storage. Never enumerate the
                // profile, other packages, preferences or granted documents.
                b.charge("cache".len() + "files".len())?;
                self.list_paths(
                    vec![Path::root(true), Path::root(false)],
                    op == ListFiles,
                    b,
                )?
            }
            List | ListFiles => {
                let path = b.files.file(first)?.clone();
                self.directory_list(&path, op == ListFiles, b)?
            }
            StreamPath | Remove | OpenInput | OpenOutput
                if self.local_context(p, first)
                    && (first != Value::BaseContext || matches!(op, StreamPath | OpenInput)) =>
            {
                let name = self.name(p, arg(1)?, b)?;
                let path = Path::root(false).child(&name)?;
                match op {
                    StreamPath => b.files.push(File(Location::Stored(path)))?,
                    Remove => {
                        let changed = !b.files.writing(&path)
                            && matches!(self.preferences.files.get(&name), Some(Entry::File(_)))
                            && tree::delete(&mut self.preferences.files, &name);
                        self.preferences.dirty |= changed;
                        Int(i32::from(changed))
                    }
                    OpenInput => {
                        let stream = self.private_reader(path)?;
                        b.files.push(stream)?
                    }
                    OpenOutput => {
                        let append = match arg(2)?.int()? {
                            0 => false,
                            32768 => true,
                            _ => return Err(Error::Framework.into()),
                        };
                        let stream = self.private_writer(path, append, b)?;
                        b.files.push(stream)?
                    }
                    _ => return Err(Bad.into()),
                }
            }
            Init | Child | ChildText => {
                let base = arg(1)?;
                if matches!(base, Value::Private(_) | Value::ListedFile(..)) != (op == Child) {
                    return Err(Bad.into());
                }
                let mut path = self.private_path(p, base, b)?;
                if op != Init {
                    let text = arg(2)?.string_ref(p, self)?;
                    b.charge(text.len())?;
                    path = path.child(&text)?;
                }
                if op == Init && path != Location::Source {
                    self.preferences.check_private()?;
                }
                b.files.init(first, Flavor::File, File(path))?;
                return Ok(None);
            }
            SameFile => {
                if !b.files.is_virtual(first) {
                    b.files.file(first)?;
                }
                first
            }
            Parent | ParentName if b.files.is_virtual(first) => Int(0),
            Name | Absolute if b.files.is_source(first) => {
                let text = if op == Name {
                    String::from("base.apk")
                } else {
                    source_path(&p.package_name)?
                };
                b.charge(text.len())?;
                self.keep_text(&text, &mut b.live)?
            }
            Name | Absolute if b.files.is_data(first) => {
                let text = if op == Name {
                    p.package_name.clone()
                } else {
                    data_dir(&p.package_name)?
                };
                b.charge(text.len())?;
                self.keep_text(&text, &mut b.live)?
            }
            Parent | ParentName | Name | Absolute => {
                let mut path = b.files.file(first)?.clone();
                let text = if matches!(op, Parent | ParentName) && path.name.is_empty() {
                    if op == Parent {
                        return Ok(Some(b.files.push(File(Location::Data))?));
                    }
                    data_dir(&p.package_name)?
                } else if op == Name {
                    String::from(path.leaf()?)
                } else {
                    if matches!(op, Parent | ParentName) {
                        path.name.truncate(tree::parent(&path.name).len());
                        if op == Parent {
                            return Ok(Some(b.files.push(File(Location::Stored(path)))?));
                        }
                    }
                    path.display(&p.package_name)
                };
                b.charge(text.len())?;
                self.keep_text(&text, &mut b.live)?
            }
            Length if b.files.is_source(first) => {
                Value::Long(p.source_bytes(|s| s.len() as i64).unwrap_or(0))
            }
            Length if b.files.is_data(first) => Value::Long(0),
            Length => {
                let path = b.files.file(first)?;
                // A writer may have appended bytes since the last flush.
                let pending = b.files.0.iter().find_map(|h| match h {
                    Writer(name, data) if name == path => Some(data.len()),
                    _ => None,
                });
                let size = pending.unwrap_or_else(|| {
                    match path.entries(&self.preferences).get(&path.name) {
                        Some(Entry::File(data)) => data.len(),
                        _ => 0,
                    }
                });
                Value::Long(size as i64)
            }
            Rename if b.files.is_virtual(first) || b.files.is_virtual(arg(1)?) => {
                for item in [first, arg(1)?] {
                    if !b.files.is_virtual(item) {
                        b.files.file(item)?;
                    }
                }
                Int(0)
            }
            Rename => {
                let from = b.files.file(first)?;
                let to = b.files.file(arg(1)?)?;
                Int(i32::from(b.files.rename(&mut self.preferences, from, to)))
            }
            Exists | CanRead | CanWrite | IsHidden | IsFile | IsDirectory | MakeDir | MakeDirs
            | Delete
                if b.files.is_source(first) =>
            {
                Int(i32::from(
                    matches!(op, Exists | CanRead | IsFile) && p.source_bytes(|_| ()).is_some(),
                ))
            }
            Exists | CanRead | CanWrite | IsHidden | IsFile | IsDirectory | MakeDir | MakeDirs
            | Delete
                if b.files.is_data(first) =>
            {
                Int(i32::from(matches!(op, Exists | CanRead | IsDirectory)))
            }
            Exists | CanRead | CanWrite | IsHidden | IsFile | IsDirectory => {
                let path = b.files.file(first)?;
                let set = path.entries(&self.preferences);
                Int(i32::from(match op {
                    // The private root and all its nodes belong to this
                    // app. Permission bits do not imply free quota.
                    Exists | CanRead | CanWrite => {
                        path.name.is_empty() || set.contains_key(&path.name)
                    }
                    IsHidden => path
                        .name
                        .rsplit('/')
                        .next()
                        .is_some_and(|n| n.starts_with('.')),
                    IsFile => matches!(set.get(&path.name), Some(Entry::File(_))),
                    _ => tree::directory(set, &path.name),
                }))
            }
            MakeDir | MakeDirs | Delete => {
                let path = b.files.file(first)?;
                let set = path.entries_mut(&mut self.preferences);
                let changed = !b.files.writing_under(path)
                    && if op == Delete {
                        tree::delete(set, &path.name)
                    } else {
                        tree::mkdir(set, &path.name, op == MakeDirs)
                    };
                self.preferences.dirty |= changed && !path.cache;
                Int(i32::from(changed))
            }
            StartInput | StartOutput => {
                let path = match self.private_path(p, arg(1)?, b)? {
                    Location::Stored(path) => path,
                    Location::Source if op == StartInput && p.source_bytes(|_| ()).is_some() => {
                        b.files
                            .init(first, Flavor::Input, Reader(Input::Source, 0))?;
                        return Ok(None);
                    }
                    _ => return Err(Failure::Checked(Fault::Missing)),
                };
                let (kind, stream) = if op == StartInput {
                    self.preferences
                        .check_private()
                        .map_err(|_| Failure::Checked(Fault::Missing))?;
                    (Flavor::Input, self.private_reader(path)?)
                } else {
                    let append = match args.get(2) {
                        None | Some(Int(0)) => false,
                        Some(Int(1)) => true,
                        _ => return Err(Bad.into()),
                    };
                    (Flavor::Output, self.private_writer(path, append, b)?)
                };
                b.files.init(first, kind, stream)?;
                return Ok(None);
            }
            ReadBlock => {
                let (id, range) = b.block(&args[1..])?;
                match b.files.slot(first)? {
                    Reader(input, pos) => input
                        .with_bytes(p, |data| bytes::read(&mut b.bytes[id][range], data, pos))??,
                    Closed(Flavor::Input) => return Err(Failure::Checked(Fault::Io)),
                    _ => return Err(Bad.into()),
                }
            }
            WriteBlock => {
                let (id, range) = b.block(&args[1..])?;
                match b.files.slot(first)? {
                    Writer(_, data) => {
                        if data.len() + range.len() > tree::MAX_FILE {
                            return Err(Error::Limit.into());
                        }
                        Arc::make_mut(data).extend_from_slice(&b.bytes[id][range]);
                    }
                    Closed(Flavor::Output) => return Err(Failure::Checked(Fault::Io)),
                    _ => return Err(Bad.into()),
                }
                return Ok(None);
            }
            Read | Available => match b.files.slot(first)? {
                Reader(input, pos) if op == Available => {
                    input.with_bytes(p, |data| Int((data.len() - *pos) as i32))?
                }
                Reader(input, pos) => input.with_bytes(p, |data| match data.get(*pos) {
                    Some(&x) => {
                        *pos += 1;
                        Int(i32::from(x))
                    }
                    None => Int(-1),
                })?,
                Closed(Flavor::Input) => return Err(Failure::Checked(Fault::Io)),
                _ => return Err(Bad.into()),
            },
            Write => {
                let value = arg(1)?.int()? as u8;
                b.charge(1)?;
                match b.files.slot(first)? {
                    Writer(_, data) => {
                        if data.len() >= tree::MAX_FILE {
                            return Err(Error::Limit.into());
                        }
                        Arc::make_mut(data).push(value);
                    }
                    Closed(Flavor::Output) => return Err(Failure::Checked(Fault::Io)),
                    _ => return Err(Bad.into()),
                }
                return Ok(None);
            }
            CloseInput => {
                let slot = b.files.slot(first)?;
                if !matches!(slot, Reader(..) | Closed(Flavor::Input)) {
                    return Err(Bad.into());
                }
                *slot = Closed(Flavor::Input);
                return Ok(None);
            }
            Flush | CloseOutput => {
                let slot = b.files.slot(first)?;
                match slot {
                    Writer(path, data) => {
                        path.publish(&mut self.preferences, data.clone())?;
                        if op == CloseOutput {
                            *slot = Closed(Flavor::Output);
                        }
                    }
                    Closed(Flavor::Output) if op == CloseOutput => (),
                    Closed(Flavor::Output) => return Err(Failure::Checked(Fault::Io)),
                    _ => return Err(Bad.into()),
                }
                return Ok(None);
            }
            _ => return Err(Bad.into()),
        };
        Ok(Some(answer))
    }

    // No host path is exposed. Each listing captures immediate names only.
    // A listed File remains bound to that path even after a rename.
    fn directory_list(&mut self, path: &Path, files: bool, b: &mut Budget) -> Result<Value> {
        let tree = path.entries(&self.preferences);
        if !tree::directory(tree, &path.name) {
            return Ok(Value::Int(0));
        }
        let mut paths = Vec::new();
        for name in tree.keys().filter(|name| tree::parent(name) == path.name) {
            if paths.len() >= tree::MAX_NODES {
                return Err(Error::Budget);
            }
            b.charge(name.len())?;
            paths.push(Path {
                cache: path.cache,
                name: name.clone(),
            });
        }
        self.list_paths(paths, files, b)
    }

    fn list_paths(&mut self, paths: Vec<Path>, files: bool, b: &mut Budget) -> Result<Value> {
        if b.arrays.len() >= platform::ARRAY_COUNT {
            return Err(Error::Budget);
        }
        let count = paths.len();
        let values = if files && count != 0 {
            // A full 32-node directory still takes a single snapshot slot.
            let Value::Private(id) = b.files.push(Handle::Listing(paths))? else {
                return Err(Bad);
            };
            (0..count)
                .map(|item| Value::ListedFile(id, item as u8))
                .collect()
        } else {
            let mut names = Vec::with_capacity(count);
            for child in paths {
                let leaf = child.leaf()?;
                names.push(self.keep_text(leaf, &mut b.live)?);
            }
            names
        };
        let key = b.arrays.len() as u8;
        b.arrays.push(values);
        Ok(Value::Directory(key))
    }

    fn private_reader(&self, path: Path) -> core::result::Result<Handle, Failure> {
        let Some(Entry::File(data)) = path.entries(&self.preferences).get(&path.name) else {
            return Err(Failure::Checked(Fault::Missing));
        };
        Ok(Handle::Reader(Input::Private(data.clone()), 0))
    }

    fn private_writer(
        &self,
        path: Path,
        append: bool,
        b: &mut Budget,
    ) -> core::result::Result<Handle, Failure> {
        let set = path.entries(&self.preferences);
        if path.name.is_empty()
            || !tree::directory(set, tree::parent(&path.name))
            || b.files.writing(&path)
        {
            return Err(Failure::Checked(Fault::Missing));
        }
        let data = match set.get(&path.name) {
            Some(Entry::Directory) => return Err(Failure::Checked(Fault::Missing)),
            Some(Entry::File(bytes)) if append => {
                b.charge(bytes.len())?;
                bytes.clone()
            }
            _ => Arc::new(Vec::new()),
        };
        Ok(Handle::Writer(path, data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d8_pocket_reopens_the_private_stream_after_each_successful_event() {
        let apk = include_bytes!("../../tests/pocket/Pocket.apk");
        let pkg = crate::Package::inspect(apk.to_vec()).unwrap();
        pkg.installable().unwrap();
        assert!(pkg.info().permissions.is_empty());
        let mut app = pkg.launch().unwrap();
        assert_eq!(app.views()[1].text, "No saved file");
        for n in 1..=4 {
            app.click(2).unwrap();
            assert_eq!(app.views()[1].text, format!("counter.bin  {n}"));
            assert!(app.needs_save());
            assert_eq!(
                app.state.preferences.files["settings/counter.bin"],
                Entry::File(Arc::new(vec![n]))
            );
        }
    }
}

#[cfg(test)]
mod data;

#[cfg(all(test, feature = "storage"))]
mod source;

#[cfg(all(test, feature = "storage"))]
mod revocation;

#[cfg(test)]
mod moves;

#[cfg(test)]
mod isolation {
    use super::*;

    #[test]
    fn a_path_is_local_to_one_exact_package_and_one_virtual_root() {
        let id = "dev.orbita.pocket";
        for invalid in [
            "",
            ".",
            "..",
            "/etc",
            "a/..",
            "a//b",
            "a/b/",
            "../home/user",
            "a\\b",
            "a\u{0000}b",
            "a/b/c/d/e/f/g",
            "x\u{202e}y",
        ] {
            assert!(Path::root(false).child(invalid).is_err(), "{invalid:?}");
        }
        for path in [
            "/home/user/Android/x.apk",
            "/data/user/0/dev.orbita.other/files/n",
            "/data/user/0/dev.orbita.pocket/files/../cache/x",
            "/data/user/0/dev.orbita.pocket2/files/n",
            "/data/user/0/dev.orbita.pocket/secrets/n",
        ] {
            assert!(Location::parse(id, path).is_err());
        }
        for root in [Path::root(false), Path::root(true)] {
            let name = root.child("фото/пример.bin").unwrap();
            assert_eq!(
                Location::parse(id, &name.display(id)),
                Ok(Location::Stored(name))
            );
        }
    }

    #[test]
    fn private_trees_reject_orphans_overflows_and_deleting_nonempty_directories() {
        let mut prefs = Preferences::default();
        let p = Path::root(false).child("a/b/n").unwrap();
        assert!(p.publish(&mut prefs, Arc::new(vec![1])).is_err());
        assert!(!tree::mkdir(&mut prefs.files, "a/b", false));
        assert!(tree::mkdir(&mut prefs.files, "a/b", true));
        assert!(!tree::delete(&mut prefs.files, "a"));
        let bytes = Arc::new(vec![34; tree::MAX_FILE]);
        p.publish(&mut prefs, bytes.clone()).unwrap();
        assert!(
            p.publish(&mut prefs, Arc::new(vec![0; tree::MAX_FILE + 1]))
                .is_err()
        );
        assert_eq!(prefs.files["a/b/n"], Entry::File(bytes.clone()));
        assert!(!tree::mkdir(&mut prefs.files, "a/b/n/other", true));
        for n in ["f", "g"] {
            Path::root(false)
                .child(n)
                .unwrap()
                .publish(&mut prefs, bytes.clone())
                .unwrap();
        }
        assert!(
            Path::root(false)
                .child("h")
                .unwrap()
                .publish(&mut prefs, bytes)
                .is_err()
        );
        assert_eq!(prefs.files.len(), 5);
        assert!(tree::delete(&mut prefs.files, "a/b/n"));
        assert!(tree::delete(&mut prefs.files, "a/b"));
        assert!(tree::delete(&mut prefs.files, "a"));
        assert!(!tree::delete(&mut prefs.files, ""));
        for idx in 2..tree::MAX_NODES {
            assert!(tree::mkdir(&mut prefs.files, &format!("dir{idx}"), false));
        }
        assert!(!tree::mkdir(&mut prefs.files, "too-many", false));
    }

    #[test]
    fn streams_respect_private_mode_append_eof_close_and_non_forgeable_handles() {
        use FileOp::*;
        use Value::{Int, Platform as S, This};
        let apk = include_bytes!("../../tests/pocket/Pocket.apk");
        let mut app = crate::Package::inspect(apk.to_vec())
            .unwrap()
            .launch()
            .unwrap();
        let mut b = Budget::new(&app.state).unwrap();
        let mut call = |op, args: &[Value]| app.state.file_call(&app.program, op, args, &mut b);
        assert!(call(OpenOutput, &[This, S("x"), Int(1)]).is_err());
        assert!(call(OpenOutput, &[This, S("../x"), Int(0)]).is_err());
        assert!(call(Write, &[Int(0), Int(2)]).is_err());
        assert!(matches!(
            call(OpenInput, &[This, S("x")]),
            Err(Failure::Checked(Fault::Missing))
        ));
        let file = call(StreamPath, &[This, S("x")]).unwrap().unwrap();
        let folder = call(Files, &[This]).unwrap().unwrap();
        for empty in [file, folder] {
            assert_eq!(call(Length, &[empty]).unwrap(), Some(Value::Long(0)));
        }
        assert!(call(Length, &[S("/home/user/secret")]).is_err());
        for (mode, byte) in [(0, -1), (32768, 9)] {
            let out = call(OpenOutput, &[This, S("x"), Int(mode)])
                .unwrap()
                .unwrap();
            assert!(call(OpenOutput, &[This, S("x"), Int(0)]).is_err());
            assert!(call(Read, &[out]).is_err());
            call(Write, &[out, Int(byte)]).unwrap();
            let n = if mode == 0 { 1 } else { 2 };
            assert!(call(Length, &[out]).is_err());
            assert_eq!(call(Length, &[file]).unwrap(), Some(Value::Long(n)));
            call(CloseOutput, &[out]).unwrap();
            call(CloseOutput, &[out]).unwrap();
            assert!(matches!(
                call(Write, &[out, Int(1)]),
                Err(Failure::Checked(Fault::Io))
            ));
        }
        let input = call(OpenInput, &[This, S("x")]).unwrap().unwrap();
        assert_eq!(call(Available, &[input]).unwrap(), Some(Int(2)));
        for x in [255, 9, -1] {
            assert_eq!(call(Read, &[input]).unwrap(), Some(Int(x)));
        }
        call(CloseInput, &[input]).unwrap();
        assert!(matches!(
            call(Read, &[input]),
            Err(Failure::Checked(Fault::Io))
        ));
        assert_eq!(call(Remove, &[This, S("x")]).unwrap(), Some(Int(1)));
        assert_eq!(call(Length, &[file]).unwrap(), Some(Value::Long(0)));
        assert_eq!(call(Remove, &[This, S("x")]).unwrap(), Some(Int(0)));
    }
}
