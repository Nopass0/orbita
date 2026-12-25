# RustCrypto Argon2 for Orbita

This is [argon2 0.5.3](https://crates.io/crates/argon2/0.5.3), licensed
under either Apache-2.0 or MIT. The SHA-256 of the crates.io archive is
`3c3610892ee6e0cbce8ae2700349fcf8f98adb0dbfbee85aec3c9179d29cc072`.
The Cargo manifests, source, tests, README and licenses come from that
archive.

The normalized Cargo manifest selects RustCrypto `cpufeatures` 0.3.2
for current Rust host builds. Its macro uses `u8::MAX` and requires
Rust 1.85. The original manifest is included as `Cargo.toml.orig`.

The only local code change adds `not(target_os = "uefi")` to the six
x86 dispatch gates in `src/lib.rs`. Upstream has no Cargo feature for
this switch. UEFI uses the crate's existing portable backend. This
keeps runtime AVX2 feature probing out of the kernel and avoids enabling
SSE on Rust's soft-float UEFI target. Host builds use upstream dispatch.
Parameter defaults, version, algorithm and API are unchanged.

To check against a downloaded, checksum-verified crate, compare
`argon2-0.5.3/src` to this directory's `src`. The six `cfg` lines
above should be the entire diff. Remove the workspace patch when
RustCrypto ships an equivalent target gate or Cargo feature.
