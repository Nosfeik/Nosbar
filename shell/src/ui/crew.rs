//! What is many pixels and nothing else, by pieces: composing a frame of a window that moves,
//! telling it from the one before and copying it. Each piece is near the processor from its
//! first picture to its last, and the hands of the glass take some (`glass::hands`).

use std::sync::Mutex;

/// Fewer pixels than this and waking somebody up costs more than it saves.
pub const MANY: usize = 160_000;
/// Rows of a piece.
pub const ROWS: usize = 64;

/// `f` of each of `items`, in any order and by any thread. It is over when it comes back.
pub fn each<T: Send>(items: Vec<T>, f: impl Fn(T) + Sync) {
    let items: Vec<_> = items.into_iter().map(|i| Mutex::new(Some(i))).collect();
    super::glass::hands::all(items.len(), |i| {
        if let Some(item) = items[i].lock().unwrap_or_else(|e| e.into_inner()).take() {
            f(item);
        }
    });
}

/// The rows of a picture `stride` bytes wide in pieces of some rows, with the first of each.
/// All of them in one if it is `px` pixels or fewer than `MANY`.
pub fn bands(data: &mut [u8], stride: usize, px: usize) -> Vec<(usize, &mut [u8])> {
    let rows = if px < MANY { data.len().div_ceil(stride.max(1)).max(1) } else { ROWS };
    data.chunks_mut((rows * stride).max(1)).enumerate().map(|(i, b)| (i * rows, b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_piece_once() {
        for n in [0usize, 1, 2, 7, 300] {
            let mut data = vec![0u8; n * 40];
            each(data.chunks_mut(40).enumerate().collect(), |(i, b): (usize, &mut [u8])| b.iter_mut().for_each(|v| *v += i as u8 | 1));
            assert!(data.chunks(40).enumerate().all(|(i, b)| b.iter().all(|v| *v == i as u8 | 1)));
        }
    }

    #[test]
    fn bands_have_all_the_rows() {
        let mut data = vec![0u8; 600 * 400 * 4];
        let all = bands(&mut data, 600 * 4, 600 * 400);
        assert_eq!((all.len(), all[1].0, all.iter().map(|b| b.1.len()).sum::<usize>()), (400usize.div_ceil(ROWS), ROWS, 600 * 400 * 4));
        assert_eq!(bands(&mut data, 600 * 4, 100).len(), 1);
    }
}
