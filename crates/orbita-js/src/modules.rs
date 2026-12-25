//! A module request suspends the interpreter with a URL. Parsing and memory
//! checks live here. The client controls the answer, including the option to
//! reject every request. There is no OS or network handle in a realm.

use super::{Caller, Error, Host, ImportMap, MESSAGE_BYTES, Realm};
use alloc::string::String;
use orbita_web::{Address, URL_LIMIT};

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
        if text.len() > MESSAGE_BYTES
            || !Address::parse(&final_url).is_some_and(|u| request.same_origin(&u))
        {
            return Err(Error::Input);
        }
        self.allow_module(text.len());
        self.store.data_mut().exchange = Exchange {
            url: None,
            source: Some((final_url, text)),
        };
        Ok(())
    }
}
