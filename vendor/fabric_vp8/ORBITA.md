# Fabric VP8 in Orbita

This directory was adapted from [fabric_vp8 0.1.3](https://crates.io/crates/fabric_vp8/0.1.3).
The SHA-256 of the crates.io archive is `f510daf743a2eadfa774e6dbffe2580ca36f1791a269337cd565389fb8f15c86`.
The upstream README, original manifest and license files are included.
See [MIT](LICENSE-MIT), [Apache 2.0](LICENSE-APACHE), the
[codec license](LICENSE-VP8) and [patent grant](PATENTS-VP8).

Production builds use `core` for formatting, errors and utilities.
Vectors and shared ownership come from `alloc`. Unit tests retain
the standard prelude. Unsafe code is forbidden.

The additional `Decoder::fixed` constructor and `supports_fixed_size`
accept nonzero dimensions up to 1920×1080 or 1080×1920. In-band dimensions
must agree with the selected size before frame storage is allocated.

The normalized manifest disables publishing and omits the external
file suite because the crates.io package excludes those fixtures.
All upstream inline tests are retained. Orbita exercises the decoder
through its WebM tests and compares frames with independent references.
