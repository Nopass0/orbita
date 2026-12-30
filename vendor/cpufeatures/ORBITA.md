# CPU selection for SHA-256 and DEX checksums in Orbita

This is [RustCrypto cpufeatures 0.2.17](https://crates.io/crates/cpufeatures/0.2.17)
under Apache-2.0 or MIT. The crates.io archive has SHA-256
`59ed5838eebb26a2bb2e58f6d5b5316989ae9d08bab10e0e6d103e656d1b0280`.
The original package manifest is in `Cargo.toml.orig`.

Upstream disables CPUID dispatch on UEFI because the default target
uses software floating point. Orbita's custom x86-64 target requires
SSE2. Its interrupt and privilege transitions preserve XMM state.
`src/x86.rs` permits just the four-feature probe that RustCrypto
`sha2` 0.10.9 uses for its SHA-256 implementation. RustCrypto `sha1`
0.10.6 requests the identical tuple for its SHA-1 implementation.
Orbita uses SHA-1 to verify DEX header checksums and the RFC 6455
WebSocket handshake, independently of signature or TLS verification.
The detector checks CPUID
availability of leaf 7 and all four features on the calling processor
by default. This avoids reusing the boot processor's answer on an AP.

An optional `orbita-admission` feature allows the kernel to register the
boot CPU after ExitBootServices and each additional CPU in the vector
state callback before publishing its worker. Every participant probes
its own CPUID leaf 0, leaf 1 and, if available, leaf 7. A two-bit atomic
mask records whether the hardware and portable selections have been
observed. A uniform set of processors can reuse the answer. An empty
or mixed set always probes the local CPU. Registration is monotonic.
No CPU can start work until it has recorded its own result. This is
a safety requirement for the feature. A guest application cannot supply
a processor ID or a feature bit to this interface.

Other probes retain the original compile-time policy. In particular
this change does not enable AVX or YMM state. Stock soft-float UEFI,
non-UEFI and non-x86-64 targets keep the upstream policy.
`src/lib.rs` uses `u8::MAX` to avoid a deprecated call at macro sites.

The standalone UEFI check below exercises local selection. Repeat it
with `--features admission` on the build command to test registration.
Each image compares the detector against the original four-feature
request. The second checks the initial and registered answers and
queries the original token again before producing any digests.

Both algorithms use the existing RustCrypto implementations for hardware,
portable fallback and padding. The profile's pinned size, table digest,
per-block checks and publication rule are unchanged.

From the repository root, build a small test using the same target and
boot its identical bytes under five CPU models with QEMU 10 and OVMF.

```sh
RUSTFLAGS='-D warnings' cargo build --locked --release \
  --manifest-path scripts/fixtures/sha-dispatch/Cargo.toml \
  --target targets/x86_64-orbita-uefi.json -Z json-target-spec \
  -Z build-std=core,compiler_builtins -Z build-std-features=compiler-builtins-mem \
  --target-dir target/sha-probe
python3 scripts/qemu-sha-dispatch.py \
  target/sha-probe/x86_64-orbita-uefi/release/orbita-sha-dispatch.efi \
  "$ORBITA_VM_OVMF_CODE" "$ORBITA_VM_OVMF_VARS"
```

The test compares both digests for 12 lengths (empty through 4 MiB) against
Python's `hashlib` on each boot. It also checks that unrelated AVX2 and
single-feature SHA requests remain disabled. Run the test again when
updating these dependencies or the firmware's saved register state.
