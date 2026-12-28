use super::super::retained::Recent;
use super::*;

#[test]
fn caller_budget_is_bounded_before_touching_the_medium() {
    struct Unread;
    impl TelegramSectors for Unread {
        fn file_len(&mut self) -> Result<u64> {
            panic!("unexpected open")
        }
        fn read_sectors(&mut self, _: u64, _: &mut [u8]) -> Result<usize> {
            panic!("unexpected read")
        }
    }
    for n in [0, 257, usize::MAX] {
        assert!(matches!(TelegramDirectory::open_for_pages(Unread,n),Err(e) if e=="page window"));
    }
}

#[test]
fn cached_blocks_follow_exact_request_order_without_reading_ahead() {
    let mut payload = vec![0; 5 * BLOCK + SECTOR];
    for (i, chunk) in payload.chunks_mut(BLOCK).enumerate() {
        chunk.fill((i + 1) as u8);
    }
    let (volume, pin) = pinned(&payload);
    for blocks in [1, 2, 3, 4, 6, 256] {
        let mut disk = Window::begin(Cursor::new(&volume), &pin).unwrap();
        disk.spare = Some(Recent::new(blocks));
        let mut recent = Vec::new();
        let mut reads = 1;
        for n in [0, 3, 1, 0, 3, 2, 4, 0, 5, 2, 1, 4, 5, 0, 3, 1] {
            if let Some(hit) = recent.iter().position(|&x| x == n) {
                recent.remove(hit);
            } else {
                reads += 1;
            }
            recent.insert(0, n);
            recent.truncate(blocks);
            let at = n * BLOCK;
            assert_eq!(
                disk.span(at..at + 512).unwrap().as_ref(),
                &payload[at..at + 512]
            );
            assert_eq!(disk.reads.len(), reads);
            assert_eq!(disk.verified, reads - 1);
        }
        for seam in [2, 5, 1, 3, 4, 1, 2] {
            let range = seam * BLOCK - 997..seam * BLOCK + 419;
            assert_eq!(disk.span(range.clone()).unwrap().as_ref(), &payload[range]);
        }
    }
}

#[test]
fn unverified_tail_of_an_older_cached_block_cannot_be_exposed() {
    let payload = vec![23; 4 * BLOCK];
    let (mut volume, pin) = pinned(&payload);
    let first = volume.len() - payload.len();
    assert!(first % SECTOR < SECTOR - 20);
    volume[first + BLOCK + 20] ^= 1;
    let mut disk = Window::begin(Cursor::new(volume), &pin).unwrap();
    disk.spare = Some(Recent::new(4));
    for at in [0, 3 * BLOCK, 2 * BLOCK, 0] {
        assert_eq!(disk.span(at..at + 1).unwrap().as_ref(), &[23]);
    }
    assert_eq!(disk.verified, 3);
    assert_eq!(disk.span(BLOCK - 2..BLOCK + 1), Err("digest"));
    let before = disk.reads.len();
    for at in [0, 3 * BLOCK, 2 * BLOCK] {
        assert_eq!(disk.span(at..at + 1), Err("digest"));
    }
    assert_eq!(disk.reads.len(), before);
}
