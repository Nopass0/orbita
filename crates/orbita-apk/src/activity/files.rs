//! A bounded Android-private directory tree. Untrusted strings never name
//! native files and stream handles are valid only in one DEX event.
use super::*;
use crate::dex::{Fault, FileOp, Flavor};
use alloc::format;
pub(crate) mod tree;
use tree::{Node as Entry, Tree};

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
        let mut text = format!("/data/user/0/{package}/{}", self.root_name());
        if !self.name.is_empty() {
            text.push('/');
            text.push_str(&self.name);
        }
        text
    }
    fn parse(package: &str, path: &str) -> Result<Self> {
        let tail = path
            .strip_prefix("/data/user/0/")
            .and_then(|s| s.strip_prefix(package))
            .and_then(|s| s.strip_prefix('/'))
            .ok_or(Error::Framework)?;
        let (kind, name) = tail
            .split_once('/')
            .map_or((tail, None), |(k, v)| (k, Some(v)));
        let root = Self::root(match kind {
            "files" => false,
            "cache" => true,
            _ => return Err(Error::Framework),
        });
        if let Some(child) = name {
            root.child(child)
        } else {
            Ok(root)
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

enum Handle {
    Empty(Flavor),
    File(Path),
    Reader(Arc<Vec<u8>>, usize),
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
    fn file(&self, v: Value) -> Result<&Path> {
        let Value::Private(id) = v else {
            return Err(Bad);
        };
        let Some(Handle::File(path)) = self.0.get(usize::from(id)) else {
            return Err(Bad);
        };
        Ok(path)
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

impl State {
    fn private_path(&self, p: &Program, arg: Value, b: &mut Budget) -> Result<Path> {
        if let Value::Private(_) = arg {
            return b.files.file(arg).cloned();
        }
        let s = arg.string_ref(p, self)?;
        b.charge(s.len())?;
        Path::parse(&p.package_name, &s)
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
        use Value::{Int, This};
        let arg = |i| args.get(i).copied().ok_or(Bad);
        let first = arg(0)?;
        let answer = match op {
            Files | Cache if matches!(first, This | Value::Application) => {
                b.files.push(File(Path::root(op == Cache)))?
            }
            StreamPath | Remove | OpenInput | OpenOutput
                if matches!(first, This | Value::Application) =>
            {
                let name = self.name(p, arg(1)?, b)?;
                let path = Path::root(false).child(&name)?;
                match op {
                    StreamPath => b.files.push(File(path))?,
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
            Init | Child => {
                let mut path = self.private_path(p, arg(1)?, b)?;
                if op == Child {
                    let text = arg(2)?.string_ref(p, self)?;
                    b.charge(text.len())?;
                    path = path.child(&text)?;
                }
                b.files.init(first, Flavor::File, File(path))?;
                return Ok(None);
            }
            SameFile => {
                b.files.file(first)?;
                first
            }
            Parent | ParentName | Name | Absolute => {
                let mut path = b.files.file(first)?.clone();
                if matches!(op, Parent | ParentName) {
                    if path.name.is_empty() {
                        return Ok(Some(Int(0)));
                    }
                    path.name.truncate(tree::parent(&path.name).len());
                    if op == Parent {
                        return Ok(Some(b.files.push(File(path))?));
                    }
                }
                let text = if op == Name {
                    if path.name.is_empty() {
                        String::from(path.root_name())
                    } else {
                        String::from(path.name.rsplit('/').next().ok_or(Bad)?)
                    }
                } else {
                    path.display(&p.package_name)
                };
                b.charge(text.len())?;
                self.keep_text(&text, &mut b.live)?
            }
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
            Exists | IsFile | IsDirectory => {
                let path = b.files.file(first)?;
                let set = path.entries(&self.preferences);
                Int(i32::from(match op {
                    Exists => path.name.is_empty() || set.contains_key(&path.name),
                    IsFile => matches!(set.get(&path.name), Some(Entry::File(_))),
                    _ => tree::directory(set, &path.name),
                }))
            }
            MakeDir | MakeDirs | Delete => {
                let path = b.files.file(first)?;
                let set = path.entries_mut(&mut self.preferences);
                let changed = !b.files.writing(path)
                    && if op == Delete {
                        tree::delete(set, &path.name)
                    } else {
                        tree::mkdir(set, &path.name, op == MakeDirs)
                    };
                self.preferences.dirty |= changed && !path.cache;
                Int(i32::from(changed))
            }
            StartInput | StartOutput => {
                let path = self.private_path(p, arg(1)?, b)?;
                let (kind, stream) = if op == StartInput {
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
                    Reader(data, pos) => bytes::read(&mut b.bytes[id][range], data, pos)?,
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
                Reader(data, pos) if op == Available => Int((data.len() - *pos) as i32),
                Reader(data, pos) => match data.get(*pos) {
                    Some(&x) => {
                        *pos += 1;
                        Int(i32::from(x))
                    }
                    None => Int(-1),
                },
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

    fn private_reader(&self, path: Path) -> core::result::Result<Handle, Failure> {
        let Some(Entry::File(data)) = path.entries(&self.preferences).get(&path.name) else {
            return Err(Failure::Checked(Fault::Missing));
        };
        Ok(Handle::Reader(data.clone(), 0))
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
            assert!(Path::parse(id, path).is_err());
        }
        for root in [Path::root(false), Path::root(true)] {
            let name = root.child("фото/пример.bin").unwrap();
            assert_eq!(Path::parse(id, &name.display(id)), Ok(name));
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
