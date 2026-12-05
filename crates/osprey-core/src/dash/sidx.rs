//! Reads the piece index (`sidx` box) of an MP4 file. A DASH track that
//! is one whole file (SegmentBase) points at this box with `indexRange`,
//! and it says where each piece starts and how long it plays. With it a
//! whole file can be played in pieces, the way the preview needs.

use crate::hls::parser::ByteRange;

/// More pieces than this means a broken box.
const MAX_REFS: usize = 200_000;

/// One piece the index lists.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Entry {
    pub range: ByteRange,
    /// Seconds.
    pub duration: f64,
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// Reads the first `sidx` box in `data`, which are the file's bytes from
/// `start` on. None when there is no box, it is cut short, or it points
/// at further index boxes (nested indexes are not followed).
pub fn parse(data: &[u8], start: u64) -> Option<Vec<Entry>> {
    // Walk the boxes until the index.
    let mut at = 0usize;
    let (pos, size) = loop {
        let size = u32_at(data, at)? as u64;
        let kind = data.get(at + 4..at + 8)?;
        let size = match size {
            1 => u64_at(data, at + 8)?,
            0 => (data.len() - at) as u64,
            s => s,
        };
        if size < 8 {
            return None;
        }
        if kind == b"sidx" {
            break (at, usize::try_from(size).ok()?);
        }
        at = at.checked_add(usize::try_from(size).ok()?)?;
    };
    let b = data.get(pos..pos.checked_add(size)?)?;
    let version = *b.get(8)?;
    let timescale = u32_at(b, 16)?;
    if timescale == 0 {
        return None;
    }
    // Version 0 has 32 bit times and offsets, version 1 has 64 bit ones.
    let (first_offset, mut at) = match version {
        0 => (u32_at(b, 24)? as u64, 28),
        _ => (u64_at(b, 28)?, 36),
    };
    at += 2; // reserved
    let count = u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize;
    at += 2;
    if count == 0 || count > MAX_REFS {
        return None;
    }
    // Offsets count from the first byte after the box.
    let mut offset = start
        .checked_add(pos as u64)?
        .checked_add(size as u64)?
        .checked_add(first_offset)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let word = u32_at(b, at)?;
        if word >> 31 == 1 {
            return None;
        }
        let length = (word & 0x7fff_ffff) as u64;
        let duration = u32_at(b, at + 4)? as f64 / timescale as f64;
        if length == 0 {
            return None;
        }
        out.push(Entry {
            range: ByteRange { offset, length },
            duration,
        });
        offset = offset.checked_add(length)?;
        at += 12;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A version 0 or 1 index with the given piece sizes, each 2 s long
    /// at a 1000 timescale.
    fn sidx(version: u8, first_offset: u64, sizes: &[u32]) -> Vec<u8> {
        let mut body = vec![version, 0, 0, 0];
        body.extend(1u32.to_be_bytes());
        body.extend(1000u32.to_be_bytes());
        if version == 0 {
            body.extend(0u32.to_be_bytes());
            body.extend((first_offset as u32).to_be_bytes());
        } else {
            body.extend(0u64.to_be_bytes());
            body.extend(first_offset.to_be_bytes());
        }
        body.extend(0u16.to_be_bytes());
        body.extend((sizes.len() as u16).to_be_bytes());
        for s in sizes {
            body.extend(s.to_be_bytes());
            body.extend(2000u32.to_be_bytes());
            body.extend(0x9000_0000u32.to_be_bytes());
        }
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend(b"sidx");
        out.extend(body);
        out
    }

    #[test]
    fn pieces_follow_the_box() {
        for version in [0, 1] {
            let b = sidx(version, 0, &[100, 250]);
            // Fetched from byte 818 of the file, so the pieces start
            // right after the box.
            let e = parse(&b, 818).unwrap();
            let end = 818 + b.len() as u64;
            assert_eq!(
                e[0].range,
                ByteRange {
                    offset: end,
                    length: 100
                }
            );
            assert_eq!(
                e[1].range,
                ByteRange {
                    offset: end + 100,
                    length: 250
                }
            );
            assert_eq!(e[1].duration, 2.0);
        }
    }

    #[test]
    fn other_boxes_before_it_and_a_gap_after_it() {
        let mut data = vec![0, 0, 0, 16];
        data.extend(b"free");
        data.extend([0u8; 8]);
        let index = sidx(0, 40, &[10]);
        data.extend(&index);
        let e = parse(&data, 1000).unwrap();
        assert_eq!(e[0].range.offset, 1000 + 16 + index.len() as u64 + 40);
    }

    #[test]
    fn broken_or_nested_indexes_are_refused() {
        assert_eq!(parse(b"", 0), None);
        assert_eq!(parse(&[0, 0, 0, 4, b'f', b'r', b'e', b'e'], 0), None);
        let full = sidx(0, 0, &[100, 200]);
        assert_eq!(parse(&full[..full.len() - 3], 0), None, "cut short");
        let mut nested = full.clone();
        let first_ref = 8 + 24;
        nested[first_ref] |= 0x80;
        assert_eq!(parse(&nested, 0), None, "points at another index");
        assert_eq!(parse(&sidx(0, 0, &[]), 0), None, "no pieces");
    }
}
