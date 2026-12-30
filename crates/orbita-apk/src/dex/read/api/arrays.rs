//! Select, link and lower small static array predicates across authenticated
//! DEX members. This report cannot be converted to a runnable Program.
use super::*;
use alloc::{collections::BTreeSet, vec};

#[path = "array_body.rs"]
mod body;
use body::{Body, Shape};

const REQUESTS: usize = 16;
const CLASSES_LIMIT: usize = 32;
const GUARD: &str = "(Ljava/lang/Object;Ljava/lang/String;)V";
const FAILURE: &str = "(Ljava/lang/String;)V";

/// A checked invoke-static in a selected method, in instruction order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArrayCall {
    /// Local method_id at the source call site.
    pub reference: usize,
    /// Index into ArrayLinks::methods. None denotes a private, local
    /// failure handler whose declaration was checked but has no code slot.
    pub target: Option<usize>,
}

/// Identity and outgoing edges of one fully decoded static method.
#[derive(Debug)]
pub struct ArrayMethod {
    /// One-based DEX containing the declaration.
    pub file: usize,
    /// Defining class's local type_id.
    pub type_id: usize,
    /// Local method_id of the declaration.
    pub id: usize,
    /// Number of lowered operations including branches and returns.
    pub operations: usize,
    /// Calls obtained from the complete body, including the failure branch.
    pub calls: Vec<ArrayCall>,
}

/// A read-only linkage report from a single authenticated APK snapshot.
/// No class has been initialized, and no generated code can escape.
pub struct ArrayLinks {
    /// Class definitions, file identity and actual range transfers.
    pub path: SignedClassPath,
    /// Selected methods, in request order.
    pub methods: Vec<ArrayMethod>,
    /// Aggregate native image size including gates, when available.
    pub native_bytes: Option<usize>,
}

impl ArrayLinks {
    /// Verify the APK, then link up to 16 exact (binary class name, method
    /// name, descriptor) triples. Supported bodies are byte/int array
    /// emptiness tests and their guarded wrappers, including the guard
    /// itself. Request all callees except the unopened exception helper.
    /// No implicit fallback to another package, DEX or framework is used.
    pub fn read_at(
        size: usize,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
        requests: &[(&str, &str, &str)],
    ) -> core::result::Result<Self, SignatureError> {
        let (verified, reads, review) = crate::signature::modules_with(size, read, |info| {
            let mut review = Review::manifest(info)?;
            review.request(requests)?;
            Ok(review)
        })?;
        // Wait for the final source revalidation before native lowering.
        let (methods, native_bytes) = review.link()?;
        Ok(Self {
            path: SignedClassPath::from_index(verified, reads, review.index),
            methods,
            native_bytes,
        })
    }
}

struct Request {
    owner: String,
    name: String,
    signature: String,
    body: Option<Body>,
}

impl Request {
    fn key(&self) -> registry::Key<'_> {
        (&self.owner, &self.name, &self.signature)
    }

    fn body(&self) -> Result<&Body> {
        self.body.as_ref().ok_or(Bad)
    }
}

struct Review {
    index: Index,
    counts: Vec<Counts>,
    requests: Vec<Request>,
    classes: BTreeSet<String>,
}

impl ModuleReview for Review {
    fn manifest(info: Info) -> Result<Self> {
        Ok(Self {
            index: Index::manifest(info)?,
            counts: Vec::new(),
            requests: Vec::new(),
            classes: BTreeSet::new(),
        })
    }

    fn index(&mut self, file: usize, bytes: &[u8], _: usize) -> Result<()> {
        if file != self.counts.len() + 1 || file > 32 {
            return Err(Error::Multidex);
        }
        self.counts.push(self.index.directory.index(file, bytes)?);
        self.index.files += 1;
        Ok(())
    }

    fn select(&mut self) -> Result<u32> {
        let directory = &mut self.index.directory;
        directory.finish()?;
        let mut mask = 0;
        for request in &mut self.requests {
            // Use exactly the public binary name lookup. It checks
            // namespaces, cycles, and same-module superclass identities.
            let location = directory.lookup(&request.owner)?.ok_or(Error::Framework)?;
            request.owner = location.descriptor.into();
            let mut owner = request.owner.as_str();
            while owner != OBJECT {
                if self.classes.contains(owner) {
                    break;
                }
                if self.classes.len() == CLASSES_LIMIT {
                    return Err(Error::Limit);
                }
                let row = directory.get(owner).ok_or(Error::Framework)?;
                if row.flags & !0x11 != 0 {
                    return Err(Error::Framework);
                }
                self.classes.insert(owner.into());
                mask |= 1 << (row.file - 1);
                let parent = row.parent.get(&directory.text);
                if parent != OBJECT {
                    let base = directory.get(parent).ok_or(Error::Framework)?;
                    if base.flags & 0x10 != 0
                        || !constructors::accessible(parent, owner, base.flags as usize, false)
                    {
                        return Err(Error::Framework);
                    }
                }
                owner = parent;
            }
        }
        Ok(mask)
    }

    fn inspect(&mut self, file: usize, bytes: &[u8], _: usize) -> Result<()> {
        let index = DexIndex::build(1, DEX_BYTES, |_, _| Ok(Cow::Borrowed(bytes)))?;
        let d = File(bytes);
        let mut work = POOL;
        let mut symbols = Symbols::checked(&d, &mut work)?;
        let directory = &self.index.directory;
        let mut declarations = Vec::new();
        let mut spans = Vec::new();
        for owner in &self.classes {
            let row = directory.get(owner).ok_or(Bad)?;
            if usize::from(row.file) != file {
                continue;
            }
            let class = index.class(owner)?.ok_or(Bad)?;
            let def = index.find(owner).ok_or(Bad)?.offset(&d)?;
            if d.word(def)? != usize::from(row.ty)
                || class.access != row.flags as usize
                || class.parent.as_deref() != Some(row.parent.get(&directory.text))
                || d.word(def + 28)? != 0
                || class.methods.iter().any(|m| m.name == "<clinit>")
            {
                return Err(Error::Framework);
            }
            for (n, request) in self
                .requests
                .iter()
                .enumerate()
                .filter(|(_, r)| r.owner == *owner)
            {
                let method = class
                    .method(&request.name, &request.signature)
                    .ok_or(Error::Framework)?;
                declarations.push((n, Body::read(&mut symbols, &class, method, &mut spans)?));
            }
        }
        let rows = body::references(&mut symbols, &self.requests, directory, file)?;
        for (n, mut body) in declarations {
            let own = rows.get(&body.id).ok_or(Bad)?;
            if own.target != Some(n) || self.requests[n].body.is_some() {
                return Err(Bad);
            }
            body.bind(&rows, &self.requests[n].signature, &self.requests)?;
            self.requests[n].body = Some(body);
        }
        Ok(())
    }
}

impl Review {
    fn request(&mut self, keys: &[(&str, &str, &str)]) -> Result<()> {
        if !(1..=REQUESTS).contains(&keys.len()) {
            return Err(Error::Limit);
        }
        for (i, &(owner, name, signature)) in keys.iter().enumerate() {
            if owner.len() > 3072 || name.len() > 512 {
                return Err(Error::Limit);
            }
            if !valid_identifier(name)
                || !matches!(signature, "([B)Z" | "([I)Z" | GUARD)
                || keys[..i].contains(&keys[i])
            {
                return Err(Error::Framework);
            }
            self.requests.push(Request {
                owner: owner.into(),
                name: name.into(),
                signature: signature.into(),
                body: None,
            });
        }
        Ok(())
    }

    fn link(&self) -> Result<(Vec<ArrayMethod>, Option<usize>)> {
        let directory = &self.index.directory;
        let mut registry = registry::Registry::default();
        let mut modules = Vec::new();
        let mut first = 0;
        for c in &self.counts {
            modules.push((registry.module(c.types, c.methods)?, first));
            first += c.methods;
        }
        let mut sites = Vec::new();
        for request in &self.requests {
            let class = directory.get(&request.owner).ok_or(Bad)?;
            let module = modules.get(usize::from(class.file) - 1).ok_or(Bad)?.0;
            sites.push(registry.declare(
                module,
                usize::from(class.ty),
                request.body()?.id,
                request.key(),
                registry::Kind::Helper,
            )?);
        }
        // Resolve one method_id per source module, even if many wrappers
        // invoke the very same guard. Two distinct rows cannot alias it.
        for (i, &(module, first)) in modules.iter().enumerate() {
            let c = self.counts[i];
            let mut imports = registry.imports(module, first, c.types, c.methods)?;
            let mut resolved = BTreeMap::new();
            for (request, site) in self
                .requests
                .iter()
                .zip(&sites)
                .filter(|(_, s)| s.file == module.file)
            {
                for call in &request.body()?.calls {
                    let Some(n) = call.target else { continue };
                    let callee = self.requests.get(n).ok_or(Bad)?;
                    let definition = directory.get(&callee.owner).ok_or(Bad)?;
                    let target = callee.body()?;
                    if target.shape == Shape::Wrapper
                        || !constructors::accessible(
                            &callee.owner,
                            &request.owner,
                            definition.flags as usize,
                            false,
                        )
                        || !constructors::accessible(
                            &callee.owner,
                            &request.owner,
                            target.access,
                            false,
                        )
                    {
                        return Err(Error::Framework);
                    }
                    if let Some(&previous) = resolved.get(&call.id) {
                        if previous != (call.class, n) {
                            return Err(Bad);
                        }
                        continue;
                    }
                    let key = callee.key();
                    let owner = registry.owner(module, call.class, key.0)?;
                    let linked = if owner.0 == site.file {
                        let local = registry.get(key).ok_or(Bad)?;
                        if local.site.method != call.id {
                            return Err(Bad);
                        }
                        local
                    } else {
                        imports.resolve(call.class, call.id, key)?.ok_or(Bad)?
                    };
                    if linked.kind != registry::Kind::Helper
                        || Some(&linked.site) != sites.get(n)
                        || owner != (linked.site.file, linked.site.class)
                    {
                        return Err(Bad);
                    }
                    resolved.insert(call.id, (call.class, n));
                }
            }
        }
        let mut reports = Vec::new();
        let mut methods = Vec::new();
        for (request, site) in self.requests.iter().zip(&sites) {
            let body = request.body()?;
            let method = body.lower(site.class, self.requests.len())?;
            reports.push(ArrayMethod {
                file: site.file,
                type_id: site.class,
                id: site.method,
                operations: method.ops.len(),
                calls: body
                    .calls
                    .iter()
                    .map(|call| ArrayCall {
                        reference: call.id,
                        target: call.target,
                    })
                    .collect(),
            });
            methods.push(Some(method));
        }
        // No callable destination for a guard's null branch.
        methods.push(None);
        #[cfg(any(
            test,
            target_os = "uefi",
            all(target_os = "none", target_arch = "aarch64")
        ))]
        let native_bytes = Some(body::measure(methods)?);
        #[cfg(not(any(
            test,
            target_os = "uefi",
            all(target_os = "none", target_arch = "aarch64")
        )))]
        let native_bytes = None;
        Ok((reports, native_bytes))
    }
}

#[cfg(all(test, any(unix, windows)))]
#[path = "array_tests.rs"]
mod tests;
