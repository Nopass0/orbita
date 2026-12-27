/// Supported compression algorithms.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum CompressionAlgorithm {
    None,
    Lz4,
    Zstd,
    Deflate,
}

/// Compression aggressiveness.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum CompressionLevel {
    Fastest,
    Balanced,
    Maximum,
}

/// Hook used by the filesystem to compress or decompress data blocks.
///
/// A backend may expose its own error type, for example to distinguish a
/// short destination buffer from invalid source data. The default keeps
/// existing implementations with unit errors source compatible.
pub trait CompressionHook<E = ()> {
    /// Codec used for this volume.
    fn algorithm(&self) -> CompressionAlgorithm;
    /// Effort selected by the volume owner.
    fn level(&self) -> CompressionLevel;
    /// Encode one block and return the number of bytes produced.
    fn compress(&self, input: &[u8], output: &mut [u8]) -> Result<usize, E>;
    /// Decode one block and return the number of bytes produced.
    fn decompress(&self, input: &[u8], output: &mut [u8]) -> Result<usize, E>;
}
