//! Which bytes of a partial image are present.

use serde::{Deserialize, Serialize};

/// A set of byte ranges, kept sorted, disjoint and coalesced.
///
/// Ranges are half-open (`start..end`) internally; only the transport speaks
/// in inclusive ends. Serialised as a list of `[start, end]` pairs, which is
/// the `.parts` file's whole content.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct RangeSet {
    ranges: Vec<(u64, u64)>,
}

impl RangeSet {
    pub(crate) fn new() -> RangeSet {
        RangeSet::default()
    }

    /// Adds `start..end`, merging with anything it touches.
    pub(crate) fn insert(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        let (mut start, mut end) = (start, end);
        let mut merged = Vec::with_capacity(self.ranges.len() + 1);
        let mut placed = false;
        for &(s, e) in &self.ranges {
            if e < start {
                merged.push((s, e));
            } else if end < s {
                if !placed {
                    merged.push((start, end));
                    placed = true;
                }
                merged.push((s, e));
            } else {
                start = start.min(s);
                end = end.max(e);
            }
        }
        if !placed {
            merged.push((start, end));
        }
        self.ranges = merged;
    }

    /// Whether every byte of `start..end` is present. An empty range is.
    pub(crate) fn contains(&self, start: u64, end: u64) -> bool {
        self.first_gap(start, end).is_none()
    }

    /// The first missing byte in `start..end`, if any.
    pub(crate) fn first_gap(&self, start: u64, end: u64) -> Option<u64> {
        let mut cursor = start;
        for &(s, e) in &self.ranges {
            if cursor >= end {
                return None;
            }
            if e <= cursor {
                continue;
            }
            if s > cursor {
                return Some(cursor);
            }
            cursor = e;
        }
        (cursor < end).then_some(cursor)
    }

    /// The start of the first present range beginning after `offset`.
    pub(crate) fn next_present_after(&self, offset: u64) -> Option<u64> {
        self.ranges.iter().map(|&(s, _)| s).find(|&s| s > offset)
    }

    /// Total bytes present.
    pub(crate) fn covered(&self) -> u64 {
        self.ranges.iter().map(|&(s, e)| e - s).sum()
    }

    /// Drops anything at or beyond `size`, for a persisted set that no longer
    /// fits the image (it was written for a different size).
    pub(crate) fn clamp(&mut self, size: u64) {
        let ranges = std::mem::take(&mut self.ranges);
        for (s, e) in ranges {
            self.insert(s, e.min(size));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserts_coalesce() {
        let mut set = RangeSet::new();
        set.insert(10, 20);
        set.insert(30, 40);
        set.insert(0, 5);
        assert_eq!(set.ranges, [(0, 5), (10, 20), (30, 40)]);
        set.insert(20, 30);
        assert_eq!(set.ranges, [(0, 5), (10, 40)]);
        set.insert(3, 12);
        assert_eq!(set.ranges, [(0, 40)]);
        assert_eq!(set.covered(), 40);
    }

    #[test]
    fn gaps_are_found() {
        let mut set = RangeSet::new();
        set.insert(0, 10);
        set.insert(20, 30);
        assert_eq!(set.first_gap(0, 30), Some(10));
        assert_eq!(set.first_gap(20, 30), None);
        assert_eq!(set.first_gap(25, 35), Some(30));
        assert!(set.contains(2, 8));
        assert!(!set.contains(8, 12));
        assert_eq!(set.next_present_after(10), Some(20));
        assert_eq!(set.next_present_after(20), None);

        set.clamp(25);
        assert_eq!(set.ranges, [(0, 10), (20, 25)]);
    }
}
