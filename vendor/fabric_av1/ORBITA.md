# Fabric AV1 in Orbita

Based on [fabric_av1 0.1.3](https://crates.io/crates/fabric_av1/0.1.3).
The crates.io archive has SHA-256
`0ce52dc7d8cd98674f8211fe9289802bfd589a60a21da848d0d8097a54a2686e`.
The original README and manifest are included. See [MIT](LICENSE-MIT),
[Apache 2.0](LICENSE-APACHE), [AV1 license](LICENSE-AV1) and
[AV1 patent grant](PATENTS-AV1).

Production builds use `core` and `alloc`. The shared wedge masks use
`spin::Once` with default features disabled. Unsafe code is forbidden.
The normalized manifest disables publishing and omits the external file
suite because those fixtures are excluded from the upstream archive.
All original inline tests remain. Standard library helpers used for
reference transforms and panic checks are confined to tests.

## Playback limits

Orbita uses [fixed::Limits and fixed::Fixed](src/fixed.rs) for WebM
Main 8-bit SDR video at a constant resolution. Both the demuxer and
decoder validate the optional av1C and each low-overhead packet. Limits
are 4096 configuration bytes, 1 MiB per packet, 96 OBUs, four coded
frames, one visible picture and 32 tiles per frame. Keys require a
sequence header in the configuration or in that packet. Key detection
comes from the bitstream. Hidden references and repeats are handled in
decode order. Resize, super-resolution, enhancement layers, alternate
profiles and HDR transfers are rejected.

The new fixed mode checks the coded dimensions immediately before frame
storage allocation in [lib.rs](src/lib.rs). Each side is bounded at 1280
and the total at 921600 pixels. An empty tile, interrupted frame or
other decoding error discards the fixed decoder state. Only a fresh
decoder positioned at a keyframe can resume. The caller reserves against
its shared video budget before constructing the decoder.

Unit tests check geometry, av1C, malformed headers, empty and incomplete
input, excessive work, repeated pictures and decoder invalidation.
[Orbita's WebM tests](../../crates/orbita-ui/src/apps/video/webm/tests.rs)
also compare the decoded planes with independent FFmpeg checksums and
exercise seeking in both directions with Opus audio.
