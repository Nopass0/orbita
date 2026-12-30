//! Authorize one destination per request. Scripts do not choose a transport
//! method. The broker keeps videos and forms on the document origin.
//! Cross-origin fetch requires anonymous HTTPS with CORS. The stack
//! obtains a non-transferable preflight grant before any POST body.
use super::{Address, Role, location};
use alloc::string::String;
use orbita_web::{BrowserRequest, CorsOrigin};

pub(super) struct Destination {
    pub url: String,
    pub anonymous: bool,
}

impl Destination {
    pub fn resolve(page: &str, value: &str, role: Role, external: bool) -> Option<Self> {
        if value.len() > location::LIMIT {
            return None;
        }
        let owner = Address::parse(page)?;
        let address = owner.resolve(value.trim())?;
        let anonymous = !owner.same_origin(&address);
        if anonymous {
            if !external
                || !matches!(
                    role,
                    Role::Script
                        | Role::Sheet
                        | Role::Import
                        | Role::Image
                        | Role::Background
                        | Role::Fetch
                )
            {
                return None;
            }
            CorsOrigin::between(&owner, &address)?;
        }
        Some(Self {
            url: address.into_string(),
            anonymous,
        })
    }
}

impl super::Request {
    /// Only the resource queue can request the larger wire allowance. The
    /// final size checks run again on receipt and after integrity verification
    /// because other resources can complete while this ticket is in flight.
    pub(super) fn transport<'a>(
        &mut self,
        page: &'a str,
        doc: &super::Document,
        assets: &super::Resources,
        group: u64,
    ) -> Option<BrowserRequest<'a>> {
        if self.anonymous && !assets.external {
            return None;
        }
        if let Some(headers) = self.headers.take() {
            if self.role != Role::Fetch || self.body.is_some() && self.range.is_some() {
                return None;
            }
            return Some(BrowserRequest::Fetch {
                document: page,
                anonymous: self.anonymous,
                headers: *headers,
                body: self.body.take(),
                range: self.range,
            });
        }
        Some(match (self.body.take(), self.range) {
            (Some(post), None) if self.role == Role::Fetch => {
                if self.anonymous {
                    BrowserRequest::AnonymousPost(page, post)
                } else {
                    BrowserRequest::Post(page, post)
                }
            }
            (None, Some(range)) if self.role == Role::Fetch => {
                BrowserRequest::Range(page, range, self.anonymous)
            }
            (None, None) => {
                if group != 0 && self.classic(doc) {
                    let max_bytes = assets.script_room(true).min(assets.classic_page_room());
                    if max_bytes > orbita_web::WIDE_CLASSIC_SCRIPT_BYTES {
                        return Some(BrowserRequest::LargeClassicScript {
                            document: page,
                            anonymous: self.anonymous,
                            max_bytes,
                        });
                    }
                    if max_bytes > orbita_web::HTTP_BODY_BYTES {
                        return Some(BrowserRequest::ClassicScript {
                            document: page,
                            anonymous: self.anonymous,
                            max_bytes,
                        });
                    }
                }
                if self.anonymous {
                    BrowserRequest::Anonymous(page)
                } else if self.role == Role::Fetch {
                    BrowserRequest::Resource(page)
                } else {
                    BrowserRequest::Asset(page, group)
                }
            }
            _ => return None,
        })
    }

    /// Do not accept a redirect to a second CDN, even if that host could
    /// otherwise be reached by a separate anonymous request.
    pub(super) fn valid_reply(&self, page: &str, final_url: &str, external: bool) -> bool {
        let Some(destination) = Destination::resolve(page, final_url, self.role, external) else {
            return false;
        };
        if self.anonymous != destination.anonymous || destination.url != final_url {
            return false;
        }
        super::same_origin(&self.url, final_url).is_some()
    }
}
