//! Local SDK surface for applications sharing the desktop's event loop.
use super::native::NativeView;

/// A window with typed SDK actions, host rendering and retained OV01 resources.
pub type Panel<A> = orbita_sdk::view::HostedWindow<NativeView, A>;
