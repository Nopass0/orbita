//! Back/forward moves parsed documents into and out of this window's cache.
//! Only decoded, ready-to-display picture messages are cloned on a cache hit.
use super::Network;
use crate::{html::Document, net};
use std::{
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};
use url::Url;

fn key(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

struct Entry<T> {
    url: String,
    expires: Instant,
    cost: usize,
    data: T,
}

struct Asset<'a> {
    kind: &'a str,
    key: String,
    url: Url,
    integrity: crate::integrity::Integrity,
    max: usize,
    start: Instant,
}

type AssetPair = (Option<Rc<str>>, Option<Rc<str>>);

fn asset_key(page: &Url, url: &Url, kind: &str, integrity: Option<&str>) -> String {
    format!(
        "{kind}:{}:{}:{url}",
        page.origin().ascii_serialization(),
        integrity.unwrap_or("")
    )
}

struct Pool<T, const ITEMS: usize, const BYTES: usize> {
    items: VecDeque<Entry<T>>,
}

impl<T, const ITEMS: usize, const BYTES: usize> Default for Pool<T, ITEMS, BYTES> {
    fn default() -> Self {
        Self {
            items: VecDeque::new(),
        }
    }
}

impl<T, const ITEMS: usize, const BYTES: usize> Pool<T, ITEMS, BYTES> {
    fn discard(&mut self, url: &str) {
        let now = Instant::now();
        self.items
            .retain(|item| item.url != key(url) && item.expires > now);
    }

    fn put(&mut self, url: &str, expires: Option<Instant>, cost: usize, data: T) {
        self.discard(url);
        let Some(expires) = expires.filter(|&t| t > Instant::now()) else {
            return;
        };
        let cost = cost + key(url).len() + size_of::<Entry<T>>();
        if cost > BYTES {
            return;
        }
        let mut total = cost + self.items.iter().map(|entry| entry.cost).sum::<usize>();
        while total > BYTES || self.items.len() >= ITEMS {
            total -= self.items.pop_front().unwrap().cost;
        }
        self.items.push_back(Entry {
            url: key(url).into(),
            expires,
            cost,
            data,
        });
    }

    fn take(&mut self, url: &str) -> Option<Entry<T>> {
        let index = self.items.iter().position(|item| item.url == key(url))?;
        self.items
            .remove(index)
            .filter(|entry| entry.expires > Instant::now())
    }
}

#[derive(Default)]
pub(crate) struct Cache {
    pages: Pool<Document, 6, { 1024 * 1024 }>,
    images: Pool<crate::Raster, 12, { 640 * 1024 }>,
    assets: Pool<Rc<str>, 8, { 384 * 1024 }>,
}

impl Cache {
    pub(crate) fn expiry(status: u16, seconds: u32) -> Option<Instant> {
        if status != 200 || seconds == 0 {
            return None;
        }
        Instant::now().checked_add(Duration::from_secs(seconds.min(300) as u64))
    }

    pub(crate) fn save(&mut self, doc: Document) {
        if doc.expires.is_some() {
            self.pages
                .put(&doc.page.url.clone(), doc.expires, doc.cache_size(), doc);
        }
    }

    pub(crate) fn restore(&mut self, url: &str) -> Option<Document> {
        let mut doc = self.pages.take(url)?.data;
        doc.page.url = url.into();
        Some(doc)
    }

    pub(crate) fn discard(&mut self, url: &str) {
        self.pages.discard(url);
    }

    pub(crate) fn refresh_images(&mut self) {
        self.images.items.clear();
        self.assets.items.clear();
    }

    /// Cache only verified script and stylesheet responses. Check the origin
    /// on hits too, including the port. Redirect hops are checked in net.
    pub(crate) fn asset(
        &mut self,
        page: &Url,
        url: Url,
        kind: &str,
        integrity: Option<&str>,
        max: usize,
        network: &mut Network,
    ) -> Option<Rc<str>> {
        if !net::valid(&url)
            || (page.origin() != url.origin()
                && (!(kind == "style" || integrity.is_some()) || !net::public_asset(page, &url)))
        {
            return None;
        }
        let policy = crate::integrity::Integrity::parse(integrity)?;
        let key = asset_key(page, &url, kind, integrity);
        if let Some(entry) = self.assets.take(&key) {
            network.hit(kind, url.as_str());
            let copy = entry.data.clone();
            self.assets.items.push_back(entry);
            return (copy.len() <= max).then_some(copy);
        }
        let start = Instant::now();
        let response = network.client.static_file(page, url.clone(), max);
        self.accept_asset(
            Asset {
                kind,
                key,
                url,
                integrity: policy,
                max,
                start,
            },
            response,
            network,
        )
    }

    /// Overlap adjacent, independent parser requests on separate connections.
    /// Execution, cache insertion, and inspector entries stay in source order.
    /// No thread survives the turn or owns any part of the document realm.
    pub(crate) fn asset_pair(
        &mut self,
        kind: &'static str,
        page: &Url,
        first: &Url,
        second: &Url,
        max: usize,
        network: &mut Network,
    ) -> Option<AssetPair> {
        if !matches!(kind, "style" | "script")
            || !net::valid(first)
            || !net::valid(second)
            || first.origin() != page.origin()
            || second.origin() != page.origin()
            || key(first.as_str()) == key(second.as_str())
            || max == 0
        {
            return None;
        }
        let second_key = asset_key(page, second, kind, None);
        let first_key = asset_key(page, first, kind, None);
        if self.assets.items.iter().any(|e| {
            e.expires > Instant::now() && (e.url == key(&first_key) || e.url == key(&second_key))
        }) {
            return None;
        }
        let doc = page.clone();
        let url = second.clone();
        let start = Instant::now();
        // If spawning or joining fails the replacement still has the
        // window's language, even when the application default differs.
        let mut client = std::mem::replace(
            &mut network.parallel,
            net::Client::new(network.client.language),
        );
        let job = std::thread::Builder::new()
            .name("browser-get".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let reply = client.static_file(&doc, url, max);
                (client, reply)
            })
            .ok()?;
        let left = self.asset(page, first.clone(), kind, None, max, network);
        let Ok((client, response)) = job.join() else {
            return Some((left, None));
        };
        network.parallel = client;
        let limit = max.saturating_sub(left.as_ref().map_or(0, |s| s.len()));
        let right = self.accept_asset(
            Asset {
                kind,
                key: second_key,
                url: second.clone(),
                integrity: Default::default(),
                max: limit,
                start,
            },
            response,
            network,
        );
        Some((left, right))
    }

    fn accept_asset(
        &mut self,
        request: Asset<'_>,
        reply: std::io::Result<net::Response>,
        network: &mut Network,
    ) -> Option<Rc<str>> {
        let Asset {
            kind,
            key,
            url,
            integrity: policy,
            max,
            start,
        } = request;
        let response = reply
            .map_err(|err| network.failure(url.as_str(), start, &err))
            .ok()?;
        network.response(&response, kind);
        let mime = response.content_type.split(';').next()?.trim();
        if response.status != 200
            || response.body.len() > max
            || !matches!(
                (kind, mime),
                ("style", "text/css") | ("script", "text/javascript" | "application/javascript")
            )
        {
            return None;
        }
        if !policy.verifies(&response.body) {
            let error = std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Subresource integrity mismatch",
            );
            network.failure(url.as_str(), start, &error);
            return None;
        }
        let text = Rc::<str>::from(
            std::str::from_utf8(&response.body)
                .ok()?
                .trim_start_matches('\u{feff}'),
        );
        self.assets.put(
            &key,
            Self::expiry(200, response.meta.cache_seconds),
            text.len(),
            text.clone(),
        );
        Some(text)
    }

    pub(crate) fn preview(&mut self, url: &str) -> Option<crate::Raster> {
        let entry = self.images.take(url)?;
        let copy = entry.data.clone();
        self.images.items.push_back(entry);
        Some(copy)
    }

    pub(crate) fn remember_image(&mut self, url: &str, ttl: u32, data: &crate::Raster) {
        if let Some(deadline) = Self::expiry(200, ttl) {
            self.images
                .put(url, Some(deadline), data.encoded.len(), data.clone());
        }
    }
}
