//! A module request suspends the interpreter with a URL. Parsing and memory
//! checks live here. The client controls the answer, including the option to
//! reject every request. There is no OS or network handle in a realm.

use super::{Caller, Error, Host, ImportMap, MESSAGE_BYTES, Realm};
use alloc::{collections::BTreeSet, string::String};
use orbita_web::{Address, URL_LIMIT};

// Imported client routers process link tables and nested component
// metadata in the same evaluation as the entry point. Charge that extra
// work to unique, validated source bytes during startup only. This is
// separate from parser fuel; no allowance survives the current evaluation.
#[derive(Default)]
pub(super) struct ImportWork {
    names: BTreeSet<String>,
    bytes: usize,
}
impl ImportWork {
    fn grant(&mut self, canonical: &str, bytes: usize) -> u64 {
        if bytes == 0 || self.names.len() >= 48 || self.names.contains(canonical) {
            return 0;
        }
        let before = self.fuel();
        self.names.insert(canonical.into());
        self.bytes = self.bytes.saturating_add(bytes);
        self.fuel() - before
    }

    pub(super) fn fuel(&self) -> u64 {
        if self.names.len() < 2 {
            return 0;
        }
        // 64 KiB of imports fit in the existing allowance. An additional
        // 24k units/byte, capped at one more compile budget, accounts for
        // the measured module linking work of split application shells.
        (self.bytes.saturating_sub(64 * 1024) as u64)
            .saturating_mul(24_000)
            .min(super::COMPILED_FUEL)
    }
}

#[derive(Default)]
pub(super) struct Exchange {
    url: Option<String>,
    source: Option<(String, String)>,
}

fn field(data: &[u8], ptr: i32, len: i32) -> Option<&str> {
    if len <= 0 || len as usize > URL_LIMIT {
        return None;
    }
    core::str::from_utf8(data.get(ptr as usize..)?.get(..len as usize)?).ok()
}

fn normalize(
    imports: &ImportMap,
    data: &[u8],
    base: i32,
    size: i32,
    name: i32,
    length: i32,
) -> Option<Address> {
    let base = Address::parse(field(data, base, size)?)?;
    let name = field(data, name, length)?;
    let url = imports.resolve(&base, name)?;
    // Normalization performs no I/O. A foreign module still needs the
    // embedder's explicit response after its anonymous CORS checks.
    (base.same_origin(&url) || orbita_web::CorsOrigin::between(&base, &url).is_some())
        .then_some(url)
}

pub(super) fn resolve(
    mut c: Caller<Host>,
    base: i32,
    size: i32,
    name: i32,
    length: i32,
    out: i32,
    cap: i32,
) -> i32 {
    let Some(memory) = c.get_export("memory").and_then(|e| e.into_memory()) else {
        return -1;
    };
    if c.data().resolutions == 0 {
        return -1;
    }
    c.data_mut().resolutions -= 1;
    let Some(url) = normalize(&c.data().imports, memory.data(&c), base, size, name, length) else {
        return -1;
    };
    let bytes = url.as_str().as_bytes();
    if cap < 0 || bytes.len() > cap as usize || memory.write(&mut c, out as usize, bytes).is_err() {
        return -1;
    }
    bytes.len() as i32
}

/// Pure web URL parsing for new URL(input, base). Returning a canonical URL
/// does not grant the page access to that origin. Fetch and module loading
/// independently validate their destinations at the network boundary.
pub(super) fn url(
    mut c: Caller<Host>,
    base: i32,
    size: i32,
    name: i32,
    length: i32,
    out: i32,
    cap: i32,
) -> i32 {
    let Some(memory) = c.get_export("memory").and_then(|e| e.into_memory()) else {
        return -1;
    };
    let data = memory.data(&c);
    let Some(input) = field(data, name, length) else {
        return -1;
    };
    let address = if size == 0 {
        Address::parse(input)
    } else {
        field(data, base, size)
            .and_then(Address::parse)
            .and_then(|u| u.resolve(input))
    };
    let Some(url) = address else {
        return -1;
    };
    let bytes = url.as_str().as_bytes();
    if cap < 0 || bytes.len() > cap as usize || memory.write(&mut c, out as usize, bytes).is_err() {
        return -1;
    }
    bytes.len() as i32
}

pub(super) fn request(mut c: Caller<Host>, name: i32, length: i32) -> Result<i32, wasmi::Error> {
    let Some(memory) = c.get_export("memory").and_then(|e| e.into_memory()) else {
        return Ok(-1);
    };
    let Some(url) = field(memory.data(&c), name, length).and_then(Address::parse) else {
        return Ok(-1);
    };
    c.data_mut().exchange = Exchange {
        url: Some(url.into_string()),
        source: None,
    };
    Err(wasmi::Error::new("waiting for a web module"))
}

pub(super) fn receive(mut c: Caller<Host>, text: i32, n: i32, url: i32, cap: i32) -> i32 {
    let Some(memory) = c.get_export("memory").and_then(|e| e.into_memory()) else {
        return -1;
    };
    let Some((final_url, source)) = c.data_mut().exchange.source.take() else {
        return -1;
    };
    if source.len() != n as usize
        || cap < 0
        || final_url.len() > cap as usize
        || memory
            .write(&mut c, text as usize, source.as_bytes())
            .is_err()
        || memory
            .write(&mut c, url as usize, final_url.as_bytes())
            .is_err()
    {
        return -1;
    }
    final_url.len() as i32
}

impl Exchange {
    pub(super) fn finish(&mut self) -> i32 {
        self.url = None;
        self.source.as_ref().map_or(-1, |(_, s)| s.len() as i32)
    }
}

impl Realm {
    /// Extra slices earned by the current startup evaluation. An embedder
    /// can account for this within its own bounded batch deadline.
    pub fn import_slices(&self) -> u16 {
        self.import_work.fuel().div_ceil(super::STEP) as u16
    }

    /// Configure the declarations visible to static and dynamic imports.
    /// This is independent of the document's module fetch permissions.
    pub fn with_imports(mut self, imports: ImportMap) -> Self {
        self.store.data_mut().imports = imports;
        self
    }

    /// The pending URL, available only during a module suspension. Check it
    /// against the document origin, including after any redirects.
    pub fn requested_module(&self) -> Option<&str> {
        self.store.data().exchange.url.as_deref()
    }

    /// Provide a UTF-8 JavaScript response and its final URL, then call
    /// [Realm::resume]. Calling resume without providing a response rejects
    /// the import. Only replies from the requested origin can be accepted.
    pub fn supply_module(&mut self, final_url: String, text: String) -> Result<(), Error> {
        let Some(request) = self.requested_module().and_then(Address::parse) else {
            return Err(Error::Idle);
        };
        let valid = Address::parse(&final_url).ok_or(Error::Input)?;
        if text.len() > MESSAGE_BYTES || !request.same_origin(&valid) {
            return Err(Error::Input);
        }
        self.allow_module(text.len());
        if self.script && self.startup_credit.is_some() {
            self.remaining += self.import_work.grant(valid.as_str(), text.len());
        }
        self.store.data_mut().exchange = Exchange {
            url: None,
            source: Some((final_url, text)),
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::ImportWork;
    use crate::{COMPILED_FUEL, MESSAGE_BYTES};

    #[test]
    fn import_work_counts_distinct_nonempty_sources_and_is_bounded() {
        let mut work = ImportWork::default();
        assert_eq!(work.grant("https://site.test/a", 64 * 1024), 0);
        assert_eq!(work.grant("https://site.test/a", MESSAGE_BYTES), 0);
        assert_eq!(work.grant("https://site.test/empty", 0), 0);
        assert_eq!(work.grant("https://site.test/b", 1), 24_000);
        assert_eq!(
            work.grant("https://site.test/c", MESSAGE_BYTES),
            COMPILED_FUEL - 24_000
        );
        for i in 0..64 {
            assert_eq!(
                work.grant(&alloc::format!("https://site.test/{i}"), MESSAGE_BYTES),
                0
            );
        }
        assert!(work.names.len() <= 48);
        assert_eq!(work.fuel(), COMPILED_FUEL);
        let mut split = ImportWork::default();
        assert_eq!(split.grant("https://site.test/a", 16 * 1024), 0);
        assert_eq!(split.grant("https://site.test/b", 48 * 1024), 0);
    }

    #[test]
    fn consecutive_suspensions_never_replenish_startup_import_fuel() {
        let mut ctx = crate::Realm::new([11; crate::SEED_BYTES]).unwrap();
        let run = |ctx: &mut crate::Realm, mode, code: &str| {
            let mut next = ctx.start(code, mode, 1);
            while next.is_pending() {
                next = ctx.resume(1);
            }
            assert!(matches!(next, core::task::Poll::Ready(Ok(_))));
        };
        run(&mut ctx, crate::Mode::Browser, "");
        run(
            &mut ctx,
            crate::Mode::Base,
            "https://example.test/start.mjs",
        );
        let mut call = ctx.start("import './a';import './b';", crate::Mode::Module, 1);
        let mut imports = 0;
        let mut prior = 0;
        while call.is_pending() {
            if let Some(name) = ctx.requested_module().map(alloc::string::String::from) {
                let body = alloc::format!("/*{}*/", ".".repeat(40 * 1024));
                assert_eq!(
                    ctx.supply_module("https://elsewhere.test/".into(), body.clone()),
                    Err(crate::Error::Input)
                );
                assert_eq!(ctx.import_slices(), prior);
                ctx.supply_module(name, body).unwrap();
                imports += 1;
                prior = ctx.import_slices();
                assert_eq!(prior > 0, imports == 2);
            }
            assert_eq!(ctx.import_slices(), prior);
            call = ctx.resume(1);
        }
        assert_eq!(imports, 2);
        assert!(matches!(call, core::task::Poll::Ready(Ok(_))));
        run(&mut ctx, crate::Mode::Value, "0");
        assert_eq!(ctx.import_slices(), 0);
    }
}
