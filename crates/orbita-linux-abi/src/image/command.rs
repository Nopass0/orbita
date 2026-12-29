//! Self-contained x86-64 commands. Each input is converted once by the
//! build host. The kernel accepts only v3 mapping plans and v4 modules.
//! No privileged file is opened on behalf of the command at launch time.
use super::{Image, desktop, validate_library};
use orbita_abi::image::command::Member;
#[cfg(not(feature = "tools"))]
pub(crate) mod plan;
#[cfg(all(not(feature = "tools"), not(any(target_os = "uefi", target_os = "none"))))]
use crate::prelude::*;
pub use orbita_abi::image::command::{
    Directory, HEADER, INTERPRETER, LINKER, MAGIC, MAX_BYTES, MAX_FILES, MAX_HELPERS,
    MAX_RESOURCE_BYTES, MAX_RESOURCES, delivery_name, helper_name, private_library_path,
    resource_data, resource_path, resource_path_for, valid_name,
};

#[cfg(all(feature = "command-pages", not(any(feature = "tools", target_os = "orbita"))))]
pub(crate) mod pages;
#[cfg(all(feature = "command-pages", not(any(feature = "tools", target_os = "orbita"))))]
pub use pages::PageCounters;

#[cfg(all(test, not(feature = "tools")))]
pub(crate) mod passes;

fn directory(source: &[u8]) -> Result<Directory<'_>, &'static str> {
    #[cfg(all(test, not(feature = "tools")))]
    passes::count(|n| n.directory += 1);
    Directory::read(source).map_err(|_| "invalid ORBIMG command directory")
}

/// Only a validated primary command requesting absolute addresses can
/// enable low mappings. The full command is still verified before loading.
pub fn needs_fixed(source: &[u8]) -> Result<bool, &'static str> {
    let dir = directory(source)?;
    let program = desktop::read(&source[dir.program.bytes])?;
    Ok(program.fixed.is_some())
}

/// Validate the complete program, its interpreter and each module before
/// the first mapping. In particular this always checks the ORBIMG format,
/// even on a build host that also knows how to import other formats.
pub fn validate(source: &[u8]) -> Result<Directory<'_>, &'static str> {
    checked(source, |_, _| {}, |_| {}).map(|(dir, _, _)| dir)
}

// The host verifier and the running system must enforce the same checks.
// The latter retains immutable plans and ranges only on complete success.
fn checked<'a>(
    source: &'a [u8],
    mut helper_plan: impl FnMut(Member<'a>, Image),
    mut library: impl FnMut(Member<'a>),
) -> Result<(Directory<'a>, Image, Image), &'static str> {
    let dir = directory(source)?;
    let program = desktop::read(&source[dir.program.bytes.clone()])?;
    if program.interpreter.as_deref() != Some(INTERPRETER) {
        return Err("unsupported command interpreter");
    }
    let linker = desktop::read(&source[dir.linker.bytes.clone()])?;
    if linker.interpreter.is_some() {
        return Err("command linker requests another interpreter");
    }
    for module in dir.libraries() {
        validate_library(&source[module.bytes.clone()])?;
        library(module);
    }
    for helper in dir.helpers() {
        let plan = desktop::read(&source[helper.bytes.clone()])?;
        if plan.fixed.is_some() || plan.interpreter.as_deref() != Some(INTERPRETER) {
            return Err("command helper requires a PIE and the application linker");
        }
        helper_plan(helper, plan);
    }
    Ok((dir, program, linker))
}

/// A complete position-independent v5 window image. The admission decision
/// is bound to the exact immutable file. No application profile or service
/// grant is selected by the name inside the file.
#[cfg(not(feature = "tools"))]
pub struct WindowProgram(plan::Command);

#[cfg(not(feature = "tools"))]
impl WindowProgram {
    /// Validate every module before allocating the process. Background
    /// windows own only sparse mappings above the low address window.
    pub fn new(image: alloc::sync::Arc<alloc::vec::Vec<u8>>) -> Result<Self, &'static str> {
        let command = plan::Command::new(image)?;
        let name = command.program().name();
        if !delivery_name(name) || name.eq_ignore_ascii_case("telegram") {
            return Err("reserved window image name");
        }
        if command.fixed() {
            return Err("a Wayland window needs a position-independent program");
        }
        Ok(Self(command))
    }

    /// ASCII basename of the program inside the validated image.
    pub fn name(&self) -> &str {
        self.0.program().name()
    }

    pub(crate) fn command(&self) -> &plan::Command {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn image(&self) -> alloc::sync::Arc<alloc::vec::Vec<u8>> {
        self.0.volume().clone()
    }
}

/// Build the complete image without executing any source file. Inputs are
/// private copies. The caller supplies the pinned Orbita linker and the
/// dependency closure. Order of discovery never affects the result.
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
pub fn import(
    name: &str,
    program: Vec<u8>,
    linker: Vec<u8>,
    modules: Vec<(String, Vec<u8>)>,
) -> Result<Vec<u8>, &'static str> {
    import_with_resources(name, program, linker, modules, Vec::new())
}

/// Build a command and attach data files to its private directory tree.
/// Only the program, linker and library records receive mapping plans.
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
pub fn import_with_resources(
    name: &str,
    program: Vec<u8>,
    linker: Vec<u8>,
    modules: Vec<(String, Vec<u8>)>,
    resources: Vec<(String, Vec<u8>)>,
) -> Result<Vec<u8>, &'static str> {
    import_with_helpers(name, program, linker, modules, Vec::new(), resources)
}

/// Convert each named sibling to a v3 PIE. Helpers share the command's
/// linker and library closure and cannot supply their own interpreter.
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
pub fn import_with_helpers(
    name: &str,
    mut program: Vec<u8>,
    mut linker: Vec<u8>,
    mut modules: Vec<(String, Vec<u8>)>,
    mut helpers: Vec<(String, Vec<u8>)>,
    mut resources: Vec<(String, Vec<u8>)>,
) -> Result<Vec<u8>, &'static str> {
    const BAD: &str = "invalid command member";
    if !valid_name(name)
        || name == LINKER
        || helpers.len() > MAX_HELPERS
        || !(1..=MAX_FILES - 2 - helpers.len()).contains(&modules.len())
        || helpers.iter().any(|(key, _)| !helper_name(name, key))
    {
        return Err(BAD);
    }
    helpers.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    if helpers.windows(2).any(|p| p[0].0 == p[1].0) {
        return Err("duplicate command helper");
    }
    modules.sort_unstable_by(|a, b| a.0.split('/').cmp(b.0.split('/')));
    if modules.windows(2).any(|p| p[0].0 == p[1].0) {
        return Err("duplicate command module");
    }
    let total = [(name, program.len()), (LINKER, linker.len())]
        .into_iter()
        .chain(
            modules
                .iter()
                .chain(&helpers)
                .map(|(n, b)| (n.as_str(), b.len())),
        )
        .try_fold(HEADER, |n, (key, size)| {
            if !(valid_name(key) || private_library_path(name, key))
                || !(64..=MAX_BYTES).contains(&size)
            {
                return Err(BAD);
            }
            n.checked_add(8 + key.len() + size)
                .filter(|n| *n <= MAX_BYTES)
                .ok_or(BAD)
        })?;
    if resources.len() > MAX_RESOURCES {
        return Err("too many command resources");
    }
    let data_size = resources.iter().try_fold(0usize, |n, (key, bytes)| {
        if !resource_path_for(name, key) || !resource_data(bytes) {
            return Err("invalid command resource");
        }
        n.checked_add(8 + key.len() + bytes.len())
            .filter(|&size| size <= MAX_RESOURCE_BYTES)
            .ok_or("command data too large")
    })?;
    let total = total
        .checked_add(data_size)
        .filter(|&size| size <= MAX_BYTES)
        .ok_or("command too large")?;
    resources.sort_unstable_by(|a, b| a.0.split('/').cmp(b.0.split('/')));
    desktop::convert(&mut program, true)?;
    super::import_member(&mut linker)?;
    let mut out = Vec::new();
    out.try_reserve_exact(total)
        .map_err(|_| "command too large")?;
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&((modules.len() + helpers.len() + 2) as u16).to_le_bytes());
    out.extend_from_slice(&(resources.len() as u16).to_le_bytes());
    let mut add = |key: &str, data: &[u8]| {
        out.extend_from_slice(&(key.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(key.as_bytes());
        out.extend_from_slice(data);
    };
    add(name, &program);
    add(LINKER, &linker);
    for (key, mut library) in modules {
        super::import_library(&mut library)?;
        add(&key, &library);
    }
    for (key, mut helper) in helpers {
        super::import_member(&mut helper)?;
        add(&key, &helper);
    }
    for (path, data) in resources {
        add(&path, &data);
    }
    validate(&out)?;
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::image::{library::tests::elf, tests::sample};

    fn image(interpreter: Option<&str>) -> Vec<u8> {
        let mut bytes = sample();
        bytes.resize(640, 0);
        if let Some(name) = interpreter {
            bytes[24..26].copy_from_slice(&256u16.to_le_bytes());
            bytes[56] = 2;
            bytes[120..176].fill(0);
            bytes[120] = 3;
            bytes[128] = 200;
            bytes[152] = (name.len() + 1) as u8;
            bytes[200..200 + name.len()].copy_from_slice(name.as_bytes());
        }
        bytes
    }

    fn program() -> Vec<u8> {
        image(Some(INTERPRETER))
    }

    fn modules() -> Vec<(String, Vec<u8>)> {
        vec![("libm.so.6".into(), elf()), ("libc.so.6".into(), elf())]
    }

    fn fixture() -> Vec<u8> {
        import("hello", program(), image(None), modules()).unwrap()
    }

    fn with_helpers(helpers: Vec<(String, Vec<u8>)>) -> Result<Vec<u8>, &'static str> {
        import_with_helpers("hello", program(), image(None), modules(), helpers, vec![])
    }

    #[cfg(not(feature = "tools"))]
    pub(crate) fn helper_fixture() -> Vec<u8> {
        named_helper_fixture("hello")
    }

    #[cfg(not(feature = "tools"))]
    pub(crate) fn named_helper_fixture(name: &str) -> Vec<u8> {
        let mut helper = program();
        helper[256] = 0xc3;
        import_with_helpers(
            name, program(), image(None), modules(), vec![("report".into(), helper)], vec![],
        ).unwrap()
    }

    #[test]
    fn helper_conversion_is_deterministic_and_preserves_images_without_helpers() {
        assert_eq!(with_helpers(vec![]).unwrap(), fixture());
        let mut entries = vec![("report".into(), program()), ("check".into(), program())];
        let file = with_helpers(entries.clone()).unwrap();
        entries.reverse();
        assert_eq!(file, with_helpers(entries.clone()).unwrap());
        let d = validate(&file).unwrap();
        assert_eq!(d.libraries().len(), 2);
        assert_eq!(d.resources().len(), 0);
        assert_eq!(
            d.helpers().map(|m| m.name).collect::<Vec<_>>(),
            ["check", "report"]
        );
        assert!(!file.windows(4).any(|s| s == b"\x7fELF"));
        entries.push(entries[0].clone());
        assert!(with_helpers(entries).is_err());
        let mut full = modules();
        full.resize_with(MAX_FILES - 2, || ("extra.so".into(), vec![]));
        let err = import_with_helpers(
            "hello",
            program(),
            image(None),
            full,
            vec![("report".into(), program())],
            vec![],
        );
        assert_eq!(err, Err("invalid command member"));
    }

    #[test]
    fn each_helper_requires_the_same_linker_and_a_complete_relocatable_v3_plan() {
        for bad in [image(None), image(Some("/bad")), absolute(0x400000), elf()] {
            assert!(with_helpers(vec![("report".into(), bad)]).is_err());
        }
        let file = with_helpers(vec![
            ("check".into(), program()),
            ("report".into(), program()),
        ])
        .unwrap();
        let dir = validate(&file).unwrap();
        for helper in dir.helpers() {
            let start = helper.bytes.start;
            let mut fixed = absolute(0x400000);
            desktop::convert(&mut fixed, true).unwrap();
            let mut bad = file.clone();
            bad[helper.bytes.clone()].copy_from_slice(&fixed);
            assert!(Directory::read(&bad).is_ok());
            assert!(validate(&bad).is_err());
            for offset in [8, 12, 16, 36, 528, 532] {
                let mut bad = file.clone();
                bad[start + offset..start + offset + 4].fill(0);
                assert!(Directory::read(&bad).is_ok());
                assert!(validate(&bad).is_err(), "offset {offset}");
            }
        }
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn helpers_mount_only_beside_the_primary_even_without_data() {
        use crate::store::Store;
        use alloc::sync::Arc;
        let file = Arc::new(helper_fixture());
        let (fs, entry) = Store::from_command(file.clone()).unwrap();
        let helper = "/opt/hello/report";
        assert_eq!(entry, "/opt/hello/hello");
        assert_eq!(fs.resolve("/usr/bin/hello").unwrap(), entry);
        assert_eq!(fs.modes[helper], 0o555);
        assert_eq!(fs.file("/usr/bin/report"), Err(2));
        let member = validate(&file).unwrap().helpers().next().unwrap();
        assert_eq!(fs.files[helper].as_ptr(), file[member.bytes].as_ptr());
        assert_eq!(WindowProgram::new(file.clone()).unwrap().name(), "hello");
        let mut bad = (*file).clone();
        let start = validate(&bad)
            .unwrap()
            .helpers()
            .next()
            .unwrap()
            .bytes
            .start;
        bad[start + 8..start + 12].fill(0);
        let bad = Arc::new(bad);
        assert!(WindowProgram::new(bad.clone()).is_err());
        assert!(Store::from_command(bad).is_err());
    }

    fn absolute(base: u64) -> Vec<u8> {
        let mut bytes = program();
        bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
        bytes[24..32].copy_from_slice(&(base + 256).to_le_bytes());
        bytes[80..88].copy_from_slice(&base.to_le_bytes());
        bytes
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn window_needs_a_full_relocatable_image_without_a_reserved_identity() {
        use alloc::sync::Arc;
        let mut source = Arc::new(fixture());
        let approved = WindowProgram::new(source.clone()).unwrap();
        Arc::make_mut(&mut source).fill(0);
        assert_eq!(approved.name(), "hello");
        assert!(validate(&approved.image()).is_ok());
        assert!(WindowProgram::new(source).is_err());
        for name in ["elf", "V8-ENGINE", "telegram", "Telegram"] {
            let item = import(name, program(), image(None), modules()).unwrap();
            assert!(WindowProgram::new(Arc::new(item)).is_err());
        }
        let fixed = import("program", absolute(0x400000), image(None), modules()).unwrap();
        assert!(WindowProgram::new(Arc::new(fixed)).is_err());
        let mut bad = fixture();
        let lib = validate(&bad).unwrap().libraries().last().unwrap().bytes;
        bad[lib.start] = 0;
        assert!(WindowProgram::new(Arc::new(bad)).is_err());
        assert!(WindowProgram::new(Arc::new(program())).is_err());
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn approved_window_mount_is_bound_to_the_snapshot_and_fresh_on_every_open() {
        use crate::store::Store;
        use alloc::sync::Arc;

        let mut source = Arc::new(helper_fixture());
        let window = WindowProgram::new(source.clone()).unwrap();
        let version = window.image();
        Arc::make_mut(&mut source).fill(0);
        assert!(Store::from_command(source).is_err());

        let (reference, expected) = Store::from_command(version.clone()).unwrap();
        let (mut fs, path) = Store::from_window(&window).unwrap();
        assert_eq!(path, expected);
        assert_eq!(fs.files, reference.files);
        assert_eq!(fs.links, reference.links);
        assert_eq!(fs.modes, reference.modes);
        assert_eq!(fs.dirs, reference.dirs);
        let dir = Directory::read(&version).unwrap();
        let helper = "/opt/hello/report";
        let bytes = fs.code_file(helper, false).unwrap();
        let original = &version[dir.helpers().next().unwrap().bytes];
        assert_eq!(bytes.as_ptr(), original.as_ptr());
        assert_eq!(fs.code_file(INTERPRETER, false), Err(13));
        assert_eq!(
            fs.code_file(INTERPRETER, true).unwrap().as_ptr(),
            version[dir.linker.bytes].as_ptr()
        );

        // Even byte-identical replacement loses the helper's authority.
        fs.insert(helper, bytes.to_vec());
        assert_eq!(fs.code_file(helper, false), Err(13));
        let (other, _) = Store::from_window(&window).unwrap();
        assert_eq!(other.code_file(helper, false).unwrap().as_ptr(), original.as_ptr());
    }

    #[test]
    fn only_a_fixed_primary_uses_the_absolute_window_with_original_aux_addresses() {
        let base = 0x400000;
        assert!(!needs_fixed(&fixture()).unwrap());
        let mut bytes = absolute(base);
        assert!(super::super::import_member(&mut bytes).is_err());
        let file = import("program", bytes, image(None), modules()).unwrap();
        assert!(needs_fixed(&file).unwrap());
        let dir = validate(&file).unwrap();
        let data = &file[dir.program.bytes.clone()];
        let program = desktop::read(data).unwrap();
        let mut memory = crate::memory::Memory::default();
        let loaded = program.load(data, &mut memory).unwrap();
        assert_eq!(loaded.base, 0);
        assert_eq!(loaded.phdr, base + 64);
        assert_eq!(loaded.entry, base + 256);
        assert_eq!(loaded.end, base + 8192);
        assert_eq!(memory.read(base, 8).unwrap(), desktop::MAGIC);
        assert!(memory.write(base + 256, &[0]).is_err());
        assert!(memory.read(base - 1, 1).is_err());
        assert!(memory.read(loaded.end, 1).is_err());
        let start = dir.program.bytes.start;
        for (at, v) in [
            (40, 0u32),
            (40, 4096),
            (40, 0x400001),
            (44, 1),
            (8, 256),
            (16, 64),
            (512, 0x401000),
            (524, 160 << 20),
            (528, 7),
        ] {
            let mut bad = file.clone();
            bad[start + at..start + at + 4].copy_from_slice(&v.to_le_bytes());
            assert!(validate(&bad).is_err());
            assert!(needs_fixed(&bad).is_err());
        }
        for address in [0, 0x100000, (160 << 20) - 4096, 160 << 20] {
            assert!(import("program", absolute(address), image(None), modules()).is_err());
        }
        assert!(import("program", absolute(base), absolute(base), modules()).is_err());
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn foreground_checks_all_members_before_granting_the_low_window() {
        use crate::runtime::console::Foreground;
        use alloc::sync::Arc;

        let fixed = import("test", absolute(0x400000), image(None), modules()).unwrap();
        let mut source = Arc::new(fixed);
        let cmd = Foreground::new(source.clone(), 100).unwrap();
        assert!(cmd.needs_fixed());
        let last = Directory::read(&source).unwrap().libraries().last().unwrap().bytes;
        Arc::make_mut(&mut source)[last.start + 24] = 1;
        // The outer directory and fixed main remain valid. A late failure
        // must not publish a partially checked admission.
        assert!(needs_fixed(&source).unwrap());
        assert!(Foreground::new(source, 100).is_err());
        assert!(cmd.needs_fixed());

        let mut source = Arc::new(helper_fixture());
        let helper = Directory::read(&source).unwrap().helpers().last().unwrap().bytes;
        Arc::make_mut(&mut source)[helper.start + 528] = 7;
        assert!(Directory::read(&source).is_ok());
        assert!(Foreground::new(source.clone(), 100).is_err());
        assert!(WindowProgram::new(source).is_err());
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn ordinary_edit_or_replacement_never_inherits_a_checked_plan() {
        use crate::store::{Store, edit};
        use alloc::{borrow::Cow, sync::Arc};

        let (mut fs, path) = Store::from_command(Arc::new(fixture())).unwrap();
        let old = fs.code_file(&path, false).unwrap();
        let original = old.plan().unwrap();
        assert!(matches!(Image::from_file(&old), Ok(Cow::Borrowed(_))));
        assert!(fs.file("/usr/lib/x86_64-linux-gnu/libm.so.6").unwrap().plan().is_none());
        fs.insert(&path, old.to_vec());
        let copy = fs.code_file(&path, false).unwrap();
        assert!(copy.plan().is_none());
        assert!(matches!(Image::from_file(&copy), Ok(Cow::Owned(_))));

        fs.files.insert(path.clone(), old.clone());
        let edited = edit(fs.files.get_mut(&path).unwrap()).unwrap();
        edited[528] = 7;
        let current = fs.code_file(&path, false).unwrap();
        assert!(current.plan().is_none());
        assert!(Image::from_file(&current).is_err());
        assert!(core::ptr::eq(old.plan().unwrap(), original));
        assert!(matches!(Image::from_file(&old), Ok(Cow::Borrowed(_))));
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn two_window_opens_share_only_the_immutable_layout() {
        use crate::runtime::wayland::Desktop;
        use alloc::sync::Arc;
        use passes::{Counts, take};

        let mut volume = Arc::new(helper_fixture());
        take();
        let window = WindowProgram::new(volume.clone()).unwrap();
        assert_eq!(take(), Counts { directory: 1, v3: 3, v4: 2, borrowed: 0 });
        Arc::make_mut(&mut volume).fill(0);
        for _ in 0..2 {
            let desktop = Desktop::open_command(&window, &[]).unwrap();
            assert_eq!(take(), Counts { borrowed: 2, ..Counts::default() });
            drop(desktop);
        }
    }

    #[test]
    fn one_canonical_version_with_no_source_headers() {
        let file = fixture();
        let mut reverse = modules();
        reverse.reverse();
        assert_eq!(
            file,
            import("hello", program(), image(None), reverse).unwrap()
        );
        let d = validate(&file).unwrap();
        assert_eq!(d.program.name, "hello");
        assert_eq!(d.libraries().next().unwrap().name, "libc.so.6");
        assert!(!file.windows(4).any(|s| s == b"\x7fELF"));
    }

    #[test]
    fn every_plan_is_validated_even_if_the_program_never_opens_that_library() {
        let file = fixture();
        let d = validate(&file).unwrap();
        for index in [
            d.program.bytes.start + 8,
            d.linker.bytes.start + 8,
            d.libraries().last().unwrap().bytes.start + 12,
        ] {
            let mut bad = file.clone();
            bad[index..index + 4].fill(0);
            assert!(Directory::read(&bad).is_ok());
            assert!(validate(&bad).is_err());
        }
        assert!(import("hello", program(), program(), modules()).is_err());
        assert!(import("hello", image(None), image(None), modules()).is_err());
        assert!(import("hello", image(Some("/ld")), image(None), modules()).is_err());
        assert!(import("hello", program(), image(None), Vec::new()).is_err());
        let mut duplicate = modules();
        duplicate[0].0 = duplicate[1].0.clone();
        assert!(import("hello", program(), image(None), duplicate).is_err());
    }

    #[test]
    fn resource_order_is_reproducible_without_reinterpreting_data_as_libraries() {
        let compile =
            |data| import_with_resources("hello", program(), image(None), modules(), data);
        assert_eq!(compile(Vec::new()).unwrap(), fixture());
        let mut files = vec![
            ("/usr/share/one-alt/icon".into(), b"first".to_vec()),
            ("/usr/share/one/icon".into(), b"second".to_vec()),
        ];
        let forward = compile(files.clone()).unwrap();
        files.reverse();
        assert_eq!(compile(files.clone()).unwrap(), forward);
        let dir = validate(&forward).unwrap();
        let first = dir.resources().next().unwrap();
        assert_eq!(first.name, "/usr/share/one/icon");
        assert_eq!(&forward[first.bytes], b"second");
        assert_eq!(dir.libraries().len(), modules().len());
        files.push(files[0].clone());
        assert!(compile(files).is_err());
        assert!(compile(vec![("/usr/share/app".into(), program())]).is_err());
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn private_library_mounts_at_the_exact_path_without_a_global_alias() {
        use crate::store::Store;
        use alloc::sync::Arc;
        let path = "/opt/hello/plugins/common.so";
        let mut libs = modules();
        libs.push((path.into(), elf()));
        let volume = Arc::new(import("hello", program(), image(None), libs).unwrap());
        let dir = validate(&volume).unwrap();
        let module = dir.libraries().next().unwrap();
        assert_eq!(module.name, path);
        let (fs, entry) = Store::from_command(volume.clone()).unwrap();
        assert_eq!(entry, "/opt/hello/hello");
        assert_eq!(fs.resolve("/usr/bin/hello").unwrap(), entry);
        assert!(fs.dirs.contains("/opt/hello/plugins"));
        assert_eq!(fs.modes[path], 0o444);
        assert_eq!(
            fs.file(path).unwrap().as_ptr(),
            volume[module.bytes.clone()].as_ptr()
        );
        assert_eq!(fs.file("/usr/lib/x86_64-linux-gnu/common.so"), Err(2));
        assert!(fs.file("/usr/lib/x86_64-linux-gnu/libc.so.6").is_ok());
        assert_eq!(fs.code_file(path, false), Err(13));
        assert_eq!(fs.code_file(path, true), Err(13));
        let mut corrupt = (*volume).clone();
        corrupt[module.bytes.start + 12..module.bytes.start + 16].fill(0);
        assert!(Directory::read(&corrupt).is_ok());
        assert!(Store::from_command(Arc::new(corrupt)).is_err());
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn shared_data_is_non_executable_and_cannot_change_another_invocation() {
        use crate::store::{Store, edit};
        use alloc::sync::Arc;
        let name = "/usr/share/app/icon.png";
        let version = Arc::new(
            import_with_resources(
                "hello",
                program(),
                image(None),
                modules(),
                vec![(name.into(), b"PNG".to_vec())],
            )
            .unwrap(),
        );
        let (mut a, _) = Store::from_command(version.clone()).unwrap();
        let (b, _) = Store::from_command(version.clone()).unwrap();
        assert!(a.dirs.contains("/usr/share/app"));
        assert_eq!(a.modes[name], 0o444);
        assert_eq!(a.files[name].as_ptr(), b.files[name].as_ptr());
        let range = validate(&version)
            .unwrap()
            .resources()
            .next()
            .unwrap()
            .bytes;
        assert_eq!(a.files[name].as_ptr(), version[range].as_ptr());
        edit(a.files.get_mut(name).unwrap()).unwrap()[0] = 0xff;
        assert_eq!(&b.files[name][..], b"PNG");
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn app_directory_supplies_siblings_and_keeps_the_command_on_path() {
        use crate::store::Store;
        use alloc::sync::Arc;
        let compile =
            |files| import_with_resources("hello", program(), image(None), modules(), files);
        for path in ["/opt/other/file", "/opt/hello/hello", "/opt/hello/hello/conf"] {
            assert!(compile(vec![(path.into(), b"x".to_vec())]).is_err());
        }
        let icon = "/opt/hello/locales/en-US.pak";
        let data = "/opt/hello/icudtl.dat";
        let version = Arc::new(
            compile(vec![
                (icon.into(), b"messages".to_vec()),
                (data.into(), b"table".to_vec()),
                ("/usr/share/hello/name".into(), b"hello".to_vec()),
            ])
            .unwrap(),
        );
        let (fs, entry) = Store::from_command(version.clone()).unwrap();
        assert_eq!(entry, "/opt/hello/hello");
        assert_eq!(fs.resolve("/usr/bin/hello").unwrap(), entry);
        assert!(fs.dirs.contains("/opt/hello/locales"));
        assert_eq!(fs.modes[entry.as_str()], 0o555);
        assert!(!fs.files.contains_key("/usr/bin/hello"));
        assert_eq!(&fs.files[icon][..], b"messages");
        assert_eq!(&fs.files[data][..], b"table");
        assert_eq!(&fs.files["/usr/share/hello/name"][..], b"hello");
        for file in validate(&version).unwrap().resources() {
            assert_eq!(fs.modes[file.name], 0o444);
            assert_eq!(fs.files[file.name].as_ptr(), version[file.bytes].as_ptr());
        }
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn command_writes_cannot_change_a_second_invocation() {
        use crate::store::{Store, edit};
        use alloc::sync::Arc;
        let version = Arc::new(fixture());
        let (mut a, entry) = Store::from_command(version.clone()).unwrap();
        let (b, _) = Store::from_command(version.clone()).unwrap();
        assert_eq!(entry, "/usr/bin/hello");
        assert!(a.command(&entry).is_none());
        for key in [
            &entry[..],
            INTERPRETER,
            "/usr/lib/x86_64-linux-gnu/libc.so.6",
        ] {
            let file = a.files.get_mut(key).unwrap();
            assert_eq!(file.as_ptr(), b.files[key].as_ptr());
            edit(file).unwrap()[0] = 0xff;
            assert_eq!(b.files[key][0], b'O');
            assert_ne!(file.as_ptr(), b.files[key].as_ptr());
        }
        assert!(validate(&version).is_ok());
    }
}
