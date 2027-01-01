//! The picture of a download: which places in the file have arrived, and
//! where bytes are landing right now. 1DM shows the same thing.
//!
//! The file, or the list of a stream's pieces, is drawn as a row of cells.
//! The interface gets one digit per cell, so an update stays small however
//! big the file is.

use std::time::{Duration, Instant};

/// Enough for a smooth row in the downloads page.
const CELLS: u64 = 96;

/// A cell counts as busy this long after bytes landed in it.
const BUSY: Duration = Duration::from_millis(1200);

pub struct PartMap {
    total: u64,
    have: Vec<u64>,
    touched: Vec<Option<Instant>>,
}

impl PartMap {
    /// `total` in the download's own unit, bytes or pieces.
    pub fn new(total: u64) -> Self {
        let cells = total.min(CELLS) as usize;
        Self {
            total,
            have: vec![0; cells],
            touched: vec![None; cells],
        }
    }

    /// Where a cell starts. One past the last cell gives the end.
    fn start(&self, cell: usize) -> u64 {
        (cell as u128 * self.total as u128 / self.have.len() as u128) as u64
    }

    /// `n` units from `at` on are here. `now` is set when they just came
    /// in, and not for what an earlier run left.
    pub fn add(&mut self, at: u64, n: u64, now: Option<Instant>) {
        let end = at.saturating_add(n).min(self.total);
        if at >= end {
            return;
        }
        let cells = self.have.len();
        let mut cell = (at as u128 * cells as u128 / self.total as u128) as usize;
        while cell + 1 < cells && self.start(cell + 1) <= at {
            cell += 1;
        }
        while cell < cells && self.start(cell) < end {
            let (from, to) = (self.start(cell), self.start(cell + 1));
            let part = end.min(to) - at.max(from);
            self.have[cell] = (self.have[cell] + part).min(to - from);
            if now.is_some() {
                self.touched[cell] = now;
            }
            cell += 1;
        }
    }

    /// One digit per cell: 0 is empty, 9 is full. The parts of a download
    /// do not end where the cells do, so a cell counts as full when all but
    /// a hundredth of it is here. A single byte would dim it otherwise.
    pub fn digits(&self) -> String {
        (0..self.have.len())
            .map(|c| {
                let size = self.start(c + 1) - self.start(c);
                match self.have[c] {
                    0 => '0',
                    h if h as u128 * 100 >= size as u128 * 99 => '9',
                    h => (b'1' + (h as u128 * 8 / size as u128).min(7) as u8) as char,
                }
            })
            .collect()
    }

    /// The cells bytes landed in a moment ago.
    pub fn busy(&self, now: Instant) -> Vec<usize> {
        self.touched
            .iter()
            .enumerate()
            .filter(|(c, t)| {
                t.is_some_and(|t| now.duration_since(t) < BUSY)
                    && self.have[*c] < self.start(c + 1) - self.start(*c)
            })
            .map(|(c, _)| c)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_fill_where_the_bytes_land() {
        let mut m = PartMap::new(96_000);
        assert_eq!(m.digits(), "0".repeat(96));
        m.add(0, 1000, None);
        m.add(95_500, 500, None);
        m.add(1000, 995, None);
        let d = m.digits();
        assert_eq!((&d[..3], &d[95..]), ("990", "5"));
        m.add(0, 96_000, None);
        assert_eq!(m.digits(), "9".repeat(96));
    }

    #[test]
    fn a_short_stream_gets_one_cell_per_piece() {
        let mut m = PartMap::new(5);
        m.add(3, 1, None);
        assert_eq!(m.digits(), "00090");
    }

    #[test]
    fn odd_sizes_add_up() {
        for total in [1u64, 95, 97, 1_000_003, u64::MAX] {
            let mut m = PartMap::new(total);
            let step = (total / 7).max(1);
            let mut at = 0;
            while at < total {
                let n = step.min(total - at);
                m.add(at, n, None);
                at += n;
            }
            assert!(
                m.digits().bytes().all(|b| b == b'9'),
                "{total}: {}",
                m.digits()
            );
        }
        // A server that sends more than it said, or a stream of nothing.
        let mut m = PartMap::new(10);
        m.add(8, 50, None);
        m.add(u64::MAX, 5, None);
        assert_eq!(m.digits(), "0000000099");
        PartMap::new(0).add(0, 1, None);
        assert_eq!(PartMap::new(0).digits(), "");
    }

    #[test]
    fn busy_cells_are_the_ones_filling_now() {
        let t = Instant::now();
        let mut m = PartMap::new(9600);
        m.add(0, 50, Some(t));
        m.add(200, 50, None);
        m.add(300, 100, Some(t));
        assert_eq!(m.busy(t), [0], "not old bytes, and not a full cell");
        assert!(m.busy(t + BUSY).is_empty());
    }
}
