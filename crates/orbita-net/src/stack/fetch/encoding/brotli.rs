//! HTTP Brotli (RFC 7932), with no shared dictionary or large-window extension.
//! The caller limits message bytes. Decoder tables and history are separate
//! and stay charged until the stream finishes, fails or is cancelled.
use super::{BAD, LARGE};
use alloc::{boxed::Box, sync::Arc, vec::Vec};
use brotli_decompressor::{
    Allocator, BrotliDecompressStream, BrotliResult, BrotliState, SliceWrapper, SliceWrapperMut,
};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const MAX_WINDOW_BITS: u8 = 22;
const PER_RESPONSE: usize = 8 * 1024 * 1024;
const ALL_RESPONSES: usize = 16 * 1024 * 1024;
static CHARGED: AtomicUsize = AtomicUsize::new(0);
const MEMORY: &str = "Недостаточно памяти для распаковки Brotli";
const WINDOW: &str = "Окно Brotli превышает 4 МиБ";

fn charge(counter: &AtomicUsize, n: usize, limit: usize) -> bool {
    counter
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(n).filter(|&sum| sum <= limit)
        })
        .is_ok()
}
struct Account {
    bytes: AtomicUsize,
    denied: AtomicBool,
    limit: usize,
}
impl Account {
    fn reserve(&self, bytes: usize) -> bool {
        if charge(&self.bytes, bytes, self.limit) {
            if charge(&CHARGED, bytes, ALL_RESPONSES) {
                return true;
            }
            self.bytes.fetch_sub(bytes, Ordering::Relaxed);
        }
        self.denied.store(true, Ordering::Relaxed);
        false
    }
    fn release(&self, bytes: usize) {
        self.bytes.fetch_sub(bytes, Ordering::Relaxed);
        CHARGED.fetch_sub(bytes, Ordering::Relaxed);
    }
}

#[derive(Clone)]
struct Pool(Arc<Account>);
#[derive(Default)]
struct Block<T> {
    data: Vec<T>,
    owner: Option<Arc<Account>>,
}
impl<T> SliceWrapper<T> for Block<T> {
    fn slice(&self) -> &[T] {
        &self.data
    }
}
impl<T> SliceWrapperMut<T> for Block<T> {
    fn slice_mut(&mut self) -> &mut [T] {
        &mut self.data
    }
}
impl<T> Drop for Block<T> {
    fn drop(&mut self) {
        if let Some(a) = &self.owner {
            let bytes = core::mem::size_of_val(&self.data[..]);
            drop(core::mem::take(&mut self.data));
            a.release(bytes);
        }
    }
}
impl<T: Clone + Default> Allocator<T> for Pool {
    type AllocatedMemory = Block<T>;
    fn alloc_cell(&mut self, len: usize) -> Block<T> {
        let Some(bytes) = len.checked_mul(size_of::<T>()) else {
            self.0.denied.store(true, Ordering::Relaxed);
            return Block::default();
        };
        if bytes == 0 || !self.0.reserve(bytes) {
            return Block::default();
        }
        let mut data = Vec::new();
        if data.try_reserve_exact(len).is_err() {
            self.0.release(bytes);
            self.0.denied.store(true, Ordering::Relaxed);
            return Block::default();
        }
        data.resize(len, T::default());
        Block {
            data,
            owner: Some(self.0.clone()),
        }
    }
    fn free_cell(&mut self, block: Block<T>) {
        drop(block);
    }
}

pub(super) struct Decoder {
    state: BrotliState<Pool, Pool, Pool>,
    account: Arc<Account>,
    total: usize,
}
impl Decoder {
    pub(super) fn new(bytes: &[u8]) -> Result<Box<Self>, &'static str> {
        Self::with_limit(bytes, PER_RESPONSE)
    }
    fn with_limit(bytes: &[u8], limit: usize) -> Result<Box<Self>, &'static str> {
        // WBITS is the first 1, 4 or 7 bits, least significant first.
        // 0b001_000_1 is reserved. Larger than 17 is coded in four bits.
        let first = *bytes.first().ok_or(BAD)?;
        if first & 0x7f == 0x11 {
            return Err(BAD);
        }
        if first & 1 != 0 && 17 + ((first >> 1) & 7) > MAX_WINDOW_BITS {
            return Err(WINDOW);
        }
        let pool = Pool(Arc::new(Account {
            bytes: AtomicUsize::new(0),
            denied: AtomicBool::new(false),
            limit,
        }));
        Ok(Box::new(Self {
            state: BrotliState::new_strict(pool.clone(), pool.clone(), pool.clone()),
            account: pool.0,
            total: 0,
        }))
    }
    pub(super) fn advance(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        output_limit: usize,
    ) -> Result<(usize, usize, bool), &'static str> {
        let mut available_in = input.len();
        let mut available_out = output.len();
        let (mut read, mut written) = (0, 0);
        let status = BrotliDecompressStream(
            &mut available_in,
            &mut read,
            input,
            &mut available_out,
            &mut written,
            output,
            &mut self.total,
            &mut self.state,
        );
        if self.account.denied.load(Ordering::Relaxed) {
            return Err(MEMORY);
        }
        if self.total > output_limit.min(orbita_web::WIDE_CLASSIC_SCRIPT_BYTES) {
            return Err(LARGE);
        }
        let done = match status {
            BrotliResult::ResultSuccess => true,
            BrotliResult::NeedsMoreInput | BrotliResult::NeedsMoreOutput if read + written > 0 => {
                false
            }
            _ => return Err(BAD),
        };
        Ok((read, written, done))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_and_pool_limits_fail_before_publishing_data() {
        assert!(matches!(Decoder::new(&[0x11]), Err(BAD)));
        assert!(matches!(
            Decoder::new(&[0x0d, 2, 128, 115, 109, 97, 108, 108, 3]),
            Err(WINDOW)
        ));
        assert!(matches!(Decoder::new(&[0x0f]), Err(WINDOW)));
        let input = [91, 255, 127, 1, 64, 34, 44, 30, 11, 36, 247, 46, 0];
        let mut small = Decoder::with_limit(&input, 1024).unwrap();
        let account = small.account.clone();
        assert_eq!(small.advance(&input, &mut [0; 32], 32), Err(MEMORY));
        drop(small);
        assert_eq!(account.bytes.load(Ordering::Relaxed), 0);
        let mut valid = Decoder::new(&input).unwrap();
        let account = valid.account.clone();
        let (_, n, finished) = valid.advance(&input, &mut [0; 32], 32).unwrap();
        assert_eq!((n, finished), (32, false));
        assert!(account.bytes.load(Ordering::Relaxed) > 0);
        drop(valid);
        assert_eq!(account.bytes.load(Ordering::Relaxed), 0);
    }
}
