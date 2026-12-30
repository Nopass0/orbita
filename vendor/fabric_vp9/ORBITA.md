# Fabric VP9 in Orbita

This directory was adapted from [fabric_vp9 0.1.3](https://crates.io/crates/fabric_vp9/0.1.3).
The SHA-256 of the crates.io archive is `ef7caebfcf27e7307abc82c1212824f895184dc3c92692831851a8cc6d4a9c67`.
The upstream README, original manifest and license files are included.
See [MIT](LICENSE-MIT), [Apache 2.0](LICENSE-APACHE), the
[codec license](LICENSE-VP9) and [patent grant](PATENTS-VP9).

Production builds use `core` for formatting, errors and utilities.
Vectors and shared ownership come from `alloc`. Unit tests retain
the standard prelude. Unsafe code is forbidden.

The additional `Decoder::fixed` constructor and `supports_fixed_size`
accept nonzero dimensions up to 1920×1080 or 1080×1920. In-band dimensions
must agree with the selected size before frame storage is allocated.
Fixed streams accept only 8-bit 4:2:0 and one visible picture
per packet. Hidden reference pictures remain available within a packet.

The normalized manifest disables publishing and omits the external
file suite because the crates.io package excludes those fixtures.
All upstream inline tests are retained. Orbita exercises the decoder
through its WebM tests and compares frames with independent references.
