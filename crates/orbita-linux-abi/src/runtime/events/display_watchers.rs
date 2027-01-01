//! Inspect saved registrations for a specific unread display endpoint.
//! Never sample readiness, walk user memory, deliver events or expose keys.
use super::{EDGE, Events, IN, Key, RDNORM, Source};
use crate::runtime::unix::{Local, observed::Observed};

impl Events {
    pub(in crate::runtime) fn display_interests(&self, server: &Local, state: &mut Observed) {
        for (&fd, entry) in &self.0 {
            let Source::Socket(socket) = entry else {
                continue;
            };
            let socket = socket.borrow();
            let Some(client) = socket.pair().filter(|q| q.receives_from(server)) else {
                continue;
            };
            state.installed = true;
            for item in self.0.values() {
                let Source::Queue(queue) = item else {
                    continue;
                };
                for (key, watch) in queue.borrow().watches.range(Key::bound(fd)) {
                    state.registered = true;
                    state.disabled |= watch.mask == 0;
                    state.rebound |= key.rebound();
                    if watch.mask & (IN | RDNORM) != 0 {
                        state.armed = true;
                        state.latched |= watch.mask & EDGE != 0
                            && watch.last & (IN | RDNORM) != 0
                            && watch.generation.0 == client.poll_generation().0;
                    }
                }
            }
        }
    }
}
