//! Authorize one destination per request. Scripts do not choose a transport
//! method. The broker keeps all videos, forms and POST on
//! the document origin. A cross-origin subresource additionally needs an
//! authenticated, anonymous GET and explicit CORS permission in the stack.
use super::{Address, Role, location};
use alloc::string::String;
use orbita_web::CorsOrigin;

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
