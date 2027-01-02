//! APK-local class_def resolution over one authenticated snapshot.
//! No DEX bytes, reader, host path or executable entry point survive.
use super::*;
#[path = "arrays.rs"]
mod arrays;
#[cfg(feature = "stream-launch")]
#[path = "cross_calls.rs"]
mod cross;
pub use arrays::{ArrayCall, ArrayLinks, ArrayMethod};
#[cfg(feature = "stream-launch")]
pub(super) use cross::Imports;

/// Location of an exact APK definition. Type IDs are local to their DEX.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassLocation<'a> {
    /// One-based DEX number.
    pub file: usize,
    /// Zero-based type_id in the defining DEX.
    pub type_id: usize,
    /// Exact descriptor from the defining class_def.
    pub descriptor: &'a str,
    /// Superclass named by the definition.
    pub parent: &'a str,
    /// Defining DEX number and local type_id if the parent is in this APK.
    pub parent_definition: Option<(usize, usize)>,
}

/// Read-only name index for a v2-verified APK, including secondary DEX.
/// This is not an executable class or evidence that its methods are supported.
pub struct SignedClassPath {
    /// Certificate and exact file digests for this snapshot.
    pub verified: VerifiedSignature,
    /// Verified range reads used to build this index.
    pub reads: SignedReads,
    /// Package name declared by the signed manifest.
    pub package: String,
    /// Minimum API declared by the authenticated manifest, when known.
    /// A package requirement never selects the operating system API.
    pub min_sdk: Option<u32>,
    /// Contiguous DEX members in this APK.
    pub files: usize,
    directory: Directory,
    #[cfg(feature = "stream-launch")]
    pub(crate) providers: Option<crate::providers::Catalog>,
}

struct Index {
    package: String,
    min_sdk: Option<u32>,
    files: usize,
    directory: Directory,
}

impl ModuleReview for Index {
    fn manifest(info: Info) -> Result<Self> {
        Ok(Self {
            package: info.id,
            min_sdk: info.min_sdk,
            files: 0,
            directory: Directory::default(),
        })
    }

    fn index(&mut self, file: usize, bytes: &[u8], _: usize) -> Result<()> {
        if file != self.files + 1 || file > 32 {
            return Err(Error::Multidex);
        }
        self.directory.index(file, bytes)?;
        self.files += 1;
        Ok(())
    }

    fn select(&mut self) -> Result<u32> {
        self.directory.finish()?;
        Ok(0) // No bodies needed. Never decompress any DEX a second time.
    }

    fn inspect(&mut self, _: usize, _: &[u8], _: usize) -> Result<()> {
        Err(Bad)
    }
}

impl SignedClassPath {
    /// Authenticate the package and index class definitions in one pass
    /// over the DEX members. All subsequent lookups use only this index.
    pub fn read_at(
        size: usize,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> core::result::Result<Self, SignatureError> {
        let (verified, reads, index) = crate::signature::modules::<Index>(size, read)?;
        Ok(Self::from_index(verified, reads, index))
    }

    fn from_index(verified: VerifiedSignature, reads: SignedReads, index: Index) -> Self {
        Self {
            verified,
            reads,
            package: index.package,
            min_sdk: index.min_sdk,
            files: index.files,
            directory: index.directory,
            #[cfg(feature = "stream-launch")]
            providers: None,
        }
    }

    #[cfg(feature = "stream-launch")]
    pub(crate) fn external_definition(&self, descriptor: &str) -> bool {
        self.directory.get(descriptor).is_none()
    }

    /// Number of unique APK class definitions.
    pub fn classes(&self) -> usize {
        self.directory.rows.len()
    }

    /// Resolve an exact Java binary name, keeping '$' in nested class names.
    /// Framework namespaces, arrays, paths and descriptors are not accepted.
    /// Missing local definitions return None. A terminal external superclass
    /// is reported by name only, without implying a platform implementation.
    pub fn lookup(&self, name: &str) -> Result<Option<ClassLocation<'_>>> {
        self.directory.lookup(name)
    }
}

impl Directory {
    fn lookup(&self, name: &str) -> Result<Option<ClassLocation<'_>>> {
        // Apply the same identifier grammar as class_name, including
        // generated D8 names such as j$.lang.Iterable$-CC. Descriptor
        // limits include the leading L and trailing semicolon.
        if name.len() > 3 * 1022
            || name.chars().count() > 1022
            || !inheritance::app_namespace(name, '.')
            || !name.split('.').all(valid_identifier)
        {
            return Err(Error::Framework);
        }
        // Compare against the descriptor sort order without allocating a
        // temporary String. Keep the terminator in the key for prefix names.
        let key = core::iter::once(b'L')
            .chain(name.bytes().map(|c| if c == b'.' { b'/' } else { c }))
            .chain(core::iter::once(b';'));
        let directory = self;
        let Ok(position) = directory
            .rows
            .binary_search_by(|item| item.owner.get(&directory.text).bytes().cmp(key.clone()))
        else {
            return Ok(None);
        };
        let row = &directory.rows[position];
        // Validate the selected chain, including same-file type identity.
        // Equal numeric IDs in two different files convey no relationship.
        let mut chain = [(0u16, 0u16); DEPTH];
        let mut current = row;
        let mut parent_definition = None;
        for i in 0..DEPTH {
            let id = (current.file, current.ty);
            if chain[..i].contains(&id) {
                return Err(Bad);
            }
            chain[i] = id;
            let owner = current.parent.get(&directory.text);
            let Some(parent) = directory.get(owner) else {
                return Ok(Some(ClassLocation {
                    file: row.file as usize,
                    type_id: row.ty as usize,
                    descriptor: row.owner.get(&directory.text),
                    parent: row.parent.get(&directory.text),
                    parent_definition,
                }));
            };
            // Both descriptors have already passed class_name.
            if !inheritance::app_namespace(&owner[1..owner.len() - 1], '/')
                || parent.file == current.file && current.parent_id != parent.ty
            {
                return Err(Bad);
            }
            if i == 0 {
                parent_definition = Some((parent.file as usize, parent.ty as usize));
            }
            current = parent;
        }
        Err(Error::Limit)
    }
}

#[test]
fn signed_class_path_checks_parent_identity_and_cycles() {
    const APK: &[u8] = include_bytes!("../../../../tests/classpath/ClassPath.apk");
    let mut index = SignedClassPath::read_at(APK.len(), |at, dst| {
        dst.copy_from_slice(APK.get(at..at + dst.len())?);
        Some(dst.len())
    })
    .unwrap();
    for name in [
        "dev.orbita.classpath.R",
        "dev.orbita.classpath.R$id",
        "dev.orbita.classpath.R$layout",
    ] {
        assert_eq!(index.lookup(name).unwrap().unwrap().file, 1);
    }

    // Mutate only this test's in-memory index, after authenticating the
    // original bytes. A local parent must use the exact local type ID.
    let find = |name| {
        index
            .directory
            .rows
            .iter()
            .position(|row| row.owner.get(&index.directory.text) == name)
            .unwrap()
    };
    let r = find("Ldev/orbita/classpath/R;");
    let id = find("Ldev/orbita/classpath/R$id;");
    let helper = find("Ldev/orbita/classpath/Helper;");
    let rows = &mut index.directory.rows;
    rows[r].parent = rows[id].owner;
    rows[r].parent_id = rows[r].ty;
    assert_eq!(index.lookup("dev.orbita.classpath.R"), Err(Bad));
    let rows = &mut index.directory.rows;
    rows[r].parent_id = rows[id].ty;
    assert!(index.lookup("dev.orbita.classpath.R").unwrap().is_some());
    // A two-module cycle must also be rejected even though the files
    // interpret their numeric type IDs in independent namespaces.
    let rows = &mut index.directory.rows;
    rows[id].parent = rows[helper].owner;
    rows[helper].parent = rows[r].owner;
    assert_eq!(index.lookup("dev.orbita.classpath.R"), Err(Bad));
}

#[cfg(any(test, feature = "stream-launch"))]
#[path = "application_loader.rs"]
mod application_loader;
