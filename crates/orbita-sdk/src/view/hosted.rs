//! In-process desktop windows. The surface owns the scene and event queue.
//! No syscall, global ABI installation or independent process is required.

use alloc::vec::Vec;
use core::ops::{Deref, DerefMut};

/// A retained scene rendered by a trusted host inside its own event loop.
/// The host must validate all resources and resolve buttons exclusively
/// against the supplied action names before it accepts a scene.
pub trait HostedSurface: Sized {
    /// Validate and compile the stock design once. A panel surrounds a
    /// host-controlled workspace, a page owns its entire scrollable area.
    fn mount(html: &str, css: &str, actions: &[&str], images: &[(&str, &[u8])], panel: bool) -> Option<Self>;

    /// Pop a one-based action number from this window's input queue.
    fn take_action(&mut self) -> Option<u64>;
}

/// A desktop component with the same typed bindings as [`super::Window`].
/// Actions and workspace state stay local to the host. User edits can change
/// the presentation, but cannot extend the immutable binding table.
pub struct HostedWindow<S, A> {
    scene: S,
    actions: Vec<A>,
}

impl<S: HostedSurface, A: Copy> HostedWindow<S, A> {
    /// Mount a compiled-in workspace panel. Use [`Self::mount`] for fallible
    /// resources. Only the stock design can reach this constructor.
    ///
    /// # Panics
    /// Panics if the embedded resources or bindings are invalid.
    pub fn new(html: &'static str, css: &'static str, bindings: &[(&str, A)]) -> Self {
        Self::mount(html, css, bindings, &[], true).expect("invalid bundled workspace panel")
    }

    /// Create a page or panel and bind registered actions to Rust values.
    /// Duplicate and malformed names are rejected before creating a scene.
    /// A local workspace panel may register 64 bindings, a page up to 32.
    pub fn mount(
        html: &str,
        css: &str,
        bindings: &[(&str, A)],
        images: &[(&str, &[u8])],
        panel: bool,
    ) -> Option<Self> {
        let max_bindings = if panel { 64 } else { 32 };
        if bindings.len() > max_bindings || html.len() > 8192 || css.len() > 8192 || images.len() > 8 {
            return None;
        }
        let mut names = Vec::with_capacity(bindings.len());
        let mut actions = Vec::with_capacity(bindings.len());
        for &(name, action) in bindings {
            if !(1..=48).contains(&name.len())
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                || names.contains(&name)
            {
                return None;
            }
            names.push(name);
            actions.push(action);
        }
        Some(Self {
            scene: S::mount(html, css, &names, images, panel)?,
            actions,
        })
    }

    /// Return the next registered action, if any, in arrival order.
    pub fn take(&mut self) -> Option<A> {
        let raw = self.scene.take_action()?.checked_sub(1)?;
        self.actions.get(usize::try_from(raw).ok()?).copied()
    }

    /// Borrow the host renderer and its read-only binding table together.
    /// This allows a host to dispatch typed custom widgets without exposing
    /// application state, function pointers or system services to markup.
    pub fn parts(&mut self) -> (&mut S, &[A]) {
        (&mut self.scene, &self.actions)
    }
}

impl<S, A> Deref for HostedWindow<S, A> {
    type Target = S;
    fn deref(&self) -> &S {
        &self.scene
    }
}

impl<S, A> DerefMut for HostedWindow<S, A> {
    fn deref_mut(&mut self) -> &mut S {
        &mut self.scene
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestScene(u64);
    impl HostedSurface for TestScene {
        fn mount(_: &str, _: &str, names: &[&str], _: &[(&str, &[u8])], _: bool) -> Option<Self> {
            (names == ["edit.save", "close"]).then_some(Self(2))
        }
        fn take_action(&mut self) -> Option<u64> {
            Some(core::mem::take(&mut self.0))
        }
    }

    #[test]
    fn local_panels_accept_64_bindings_while_pages_remain_limited_to_32() {
        struct Last(u64);
        impl HostedSurface for Last {
            fn mount(_: &str, _: &str, names: &[&str], _: &[(&str, &[u8])], _: bool) -> Option<Self> {
                Some(Self(names.len() as u64))
            }
            fn take_action(&mut self) -> Option<u64> { Some(self.0) }
        }
        let names = (1..=65).map(|n| alloc::format!("browser.{n}")).collect::<Vec<_>>();
        let table = names.iter().enumerate().map(|(i, name)| (name.as_str(), i)).collect::<Vec<_>>();
        for (panel, limit) in [(false, 32), (true, 64)] {
            let mount = |n| HostedWindow::<Last, _>::mount("", "", &table[..n], &[], panel);
            assert_eq!(mount(limit).unwrap().take(), Some(limit - 1));
            assert!(mount(limit + 1).is_none());
        }
    }

    #[test]
    fn hosted_bindings_are_per_window_and_reject_unknown_indices() {
        type TestWindow = HostedWindow<TestScene, i32>;
        let mut editor = TestWindow::new("", "", &[("edit.save", 7), ("close", -1)]);
        let mut other = TestWindow::new("", "", &[("edit.save", 8), ("close", 3)]);
        assert_eq!(editor.take(), Some(-1));
        assert_eq!(editor.take(), None);
        assert_eq!(other.take(), Some(3));
        other.0 = u64::MAX;
        assert_eq!(other.take(), None);
        assert!(TestWindow::mount("", "", &[("close", 0), ("close", 2)], &[], false).is_none());
    }
}
