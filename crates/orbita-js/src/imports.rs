//! Document-scoped import maps. Everything here is a pure URL operation.
//! The module loader still needs a validated response from the browser.
use alloc::{string::String, vec::Vec};
use orbita_web::{Address, URL_LIMIT};

const MAX_ENTRIES: usize = 128;
const MAX_SCOPES: usize = 16;
const MAX_BYTES: usize = 64 * 1024;

#[derive(Default)]
struct Rules(Vec<(String, Option<Address>)>);

/// A key mapped to null explicitly blocks resolution, including fallbacks
/// through a less specific scope.
enum Lookup {
    Skip,
    Matched(Option<Address>),
}

fn relative(specifier: &str) -> bool {
    specifier.starts_with('/') || specifier.starts_with("./") || specifier.starts_with("../")
}

fn encoded_separator(specifier: &str) -> bool {
    specifier.as_bytes().windows(3).any(|s| {
        s[0] == b'%' && (s[1..].eq_ignore_ascii_case(b"2f") || s[1..].eq_ignore_ascii_case(b"5c"))
    })
}

fn clean(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= URL_LIMIT
        && name.trim() == name
        && !name.contains(['\\', '#'])
        && !name.contains(char::is_control)
}

fn explicit(base: &Address, name: &str) -> Option<Address> {
    if relative(name) {
        base.resolve(name)
    } else {
        Address::parse(name)
    }
}

fn key(base: &Address, name: &str) -> Option<String> {
    if !clean(name) {
        return None;
    }
    if relative(name) || name.split('/').next()?.contains(':') {
        Some(explicit(base, name)?.into_string())
    } else {
        Some(String::from(name))
    }
}

impl Rules {
    fn lookup(&self, name: &str) -> Lookup {
        for (key, dest) in &self.0 {
            if name == key {
                return Lookup::Matched(dest.clone());
            }
            if key.ends_with('/')
                && let Some(tail) = name.strip_prefix(key.as_str())
            {
                let target = dest.as_ref().and_then(|base| {
                    // Directory aliases cannot walk outside their mapped
                    // directory, including through encoded dot segments.
                    if tail.starts_with('/') || encoded_separator(tail) {
                        return None;
                    }
                    let target = base.resolve(tail)?;
                    target.as_str().starts_with(base.as_str()).then_some(target)
                });
                return Lookup::Matched(target);
            }
        }
        Lookup::Skip
    }
}

/// A bounded set of normalized import aliases for a single page. Names are
/// matched longest first. A scope is resolved against the map's base URL.
#[derive(Default)]
pub struct ImportMap {
    top: Rules,
    scopes: Vec<(String, Rules)>,
    count: usize,
    bytes: usize,
}

impl ImportMap {
    /// Merge one declaration. The first definition of a normalized key
    /// within a scope wins. Invalid targets become blocked entries. Invalid
    /// names or exhausted capacity leave the map unchanged.
    pub fn insert(
        &mut self,
        base: &Address,
        scope: Option<&str>,
        name: &str,
        target: Option<&str>,
    ) -> bool {
        if self.count == MAX_ENTRIES {
            return false;
        }
        let Some(key) = key(base, name) else {
            return false;
        };
        let dest = target
            .filter(|s| clean(s))
            .and_then(|s| explicit(base, s))
            .filter(|url| {
                !key.ends_with('/') || (url.as_str().ends_with('/') && !url.as_str().contains('?'))
            });
        let mut bytes = self.bytes + key.len() + dest.as_ref().map_or(0, |url| url.as_str().len());
        if bytes > MAX_BYTES {
            return false;
        }
        let rules = if let Some(raw) = scope {
            let Some(scope) = base.resolve(raw).filter(|_| clean(raw)) else {
                return false;
            };
            let index = if let Some(i) = self.scopes.iter().position(|(s, _)| s == scope.as_str()) {
                i
            } else {
                bytes += scope.as_str().len();
                if bytes > MAX_BYTES || self.scopes.len() == MAX_SCOPES {
                    return false;
                }
                let index = self
                    .scopes
                    .partition_point(|(s, _)| s.len() > scope.as_str().len());
                self.scopes
                    .insert(index, (scope.into_string(), Rules::default()));
                index
            };
            &mut self.scopes[index].1.0
        } else {
            &mut self.top.0
        };
        if rules.iter().any(|(k, _)| k == &key) {
            return false;
        }
        let index = rules.partition_point(|(k, _)| k.len() > key.len());
        rules.insert(index, (key, dest));
        self.count += 1;
        self.bytes = bytes;
        true
    }

    /// Normalize a module specifier without doing I/O. Both browser engines
    /// must pass the resulting address through the document's network policy,
    /// including MIME, redirect, integrity, credential and CORS checks.
    pub fn resolve_web(&self, referrer: &Address, name: &str) -> Option<Address> {
        let url = self.resolve(referrer, name)?;
        (referrer.same_origin(&url) || orbita_web::CorsOrigin::between(referrer, &url).is_some())
            .then_some(url)
    }

    pub(super) fn resolve(&self, referrer: &Address, name: &str) -> Option<Address> {
        if self.count == 0 {
            return explicit(referrer, name);
        }
        let normalized = key(referrer, name)?;
        for (scope, rules) in &self.scopes {
            if (referrer.as_str() == scope
                || (scope.ends_with('/') && referrer.as_str().starts_with(scope)))
                && let Lookup::Matched(url) = rules.lookup(&normalized)
            {
                return url;
            }
        }
        match self.top.lookup(&normalized) {
            Lookup::Matched(url) => url,
            Lookup::Skip => Address::parse(&normalized),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn longest_scopes_exact_urls_blocking_and_prefix_boundaries() {
        let doc = Address::parse("https://example.test/docs/page").unwrap();
        let worker = doc.resolve("./lib/app/page.mjs").unwrap();
        let mut map = ImportMap::default();
        assert!(map.insert(&doc, None, "@ui/", Some("../dist/")));
        assert!(map.insert(&doc, None, "@ui/theme/", Some("./css/")));
        assert!(map.insert(&doc, None, "@ui/theme/night", Some("./night.mjs")));
        assert!(!map.insert(&doc, None, "@ui/", Some("/changed/")));
        assert!(map.insert(&doc, None, "./shared.mjs", Some("/replacement.mjs")));
        assert!(map.insert(&doc, Some("./lib/"), "@ui/widget", Some("/old.mjs")));
        assert!(map.insert(&doc, Some("./lib/app/"), "@ui/lock", None));
        assert!(map.insert(
            &doc,
            Some("./lib/app/page.mjs"),
            "@ui/test",
            Some("./exact.mjs")
        ));
        assert!(map.insert(&doc, None, "bad/", Some("/no-slash")));
        assert!(map.insert(&doc, None, "/private", Some("file:///root")));
        for (name, path) in [
            ("@ui/theme/night", "/docs/night.mjs"),
            ("@ui/theme/day", "/docs/css/day"),
            ("@ui/test", "/docs/exact.mjs"),
            ("@ui/widget", "/old.mjs"),
            ("@ui/other", "/dist/other"),
            ("../../shared.mjs", "/replacement.mjs"),
            ("./local.mjs", "/docs/lib/app/local.mjs"),
        ] {
            assert_eq!(map.resolve(&worker, name).unwrap().target(), path);
        }
        for name in [
            "@ui/lock",
            "bad/n",
            "unknown",
            "@ui/../x",
            "@ui/%2e%2E/x",
            "@ui//dist/x",
            "@ui/a%2fx",
            "@ui/a%5Cx",
            "/private",
            "file:///data",
            "node:fs",
        ] {
            assert!(map.resolve(&worker, name).is_none(), "{name}");
        }
        assert_eq!(
            map.resolve(&doc, "@ui/lock").unwrap().target(),
            "/dist/lock"
        );
    }

    #[test]
    fn entry_scope_and_normalized_size_limits_are_independent() {
        let doc = Address::parse("https://example.test/").unwrap();
        let mut map = ImportMap::default();
        for n in 0..MAX_SCOPES {
            assert!(map.insert(&doc, Some(&format!("/{n}/")), "key", Some("/local")));
        }
        assert!(!map.insert(&doc, Some("/extra/"), "key", Some("/local")));
        for n in MAX_SCOPES..MAX_ENTRIES {
            assert!(map.insert(&doc, None, &format!("key{n}"), Some("/local")));
        }
        assert!(!map.insert(&doc, None, "last", Some("/local")));
        let mut big = ImportMap::default();
        let target = format!("/{}", "x".repeat(2000));
        let accepted = (0..MAX_ENTRIES)
            .filter(|n| big.insert(&doc, None, &format!("key{n}"), Some(&target)))
            .count();
        assert!(accepted > 30 && accepted < MAX_ENTRIES);
        assert!(big.bytes <= MAX_BYTES);
    }
}
