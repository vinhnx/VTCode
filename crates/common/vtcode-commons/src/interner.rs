//! Arena-based string interner for memory-efficient string deduplication.
//!
//! Stores all strings in a single contiguous buffer to minimize allocations
//! and improve cache locality. Uses a hash-based lookup for O(1) interning.
//!
//! # Example
//!
//! ```
//! use vtcode_commons::interner::StringInterner;
//!
//! let mut interner = StringInterner::new();
//! let id1 = interner.intern("src/lib.rs");
//! let id2 = interner.intern("src/lib.rs");
//! assert_eq!(id1, id2);
//! assert_eq!(interner.get(id1), Some("src/lib.rs"));
//! ```

use std::hash::{Hash, Hasher};

use hashbrown::HashMap;
use rustc_hash::FxHasher;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

/// Type alias for HashMap with u64 keys that are already hashed.
type U64NoHashMap<V> = HashMap<u64, V, rustc_hash::FxBuildHasher>;

/// A compact identifier for an interned string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub struct StringId(u32);

impl StringId {
    /// Create a new StringId from a raw u32 value.
    #[inline]
    const fn new(id: u32) -> Self {
        Self(id)
    }

    /// Get the raw u32 value.
    #[inline]
    pub const fn as_u32(self) -> u32 {
        self.0
    }
}

/// Narrow a size to a `u32` offset, failing loud instead of truncating.
///
/// Offsets are stored as `u32`, so an arena past 4 GiB cannot be addressed
/// exactly. Wrapping would silently alias a later string onto an earlier
/// handle's bytes; the assert makes that input a crash at the boundary,
/// matching the workspace loud-overflow policy.
#[allow(
    clippy::cast_possible_truncation,
    reason = "the assert bounds the value to u32::MAX before the cast"
)]
fn bounded_offset(value: usize) -> u32 {
    assert!(value <= u32::MAX as usize, "string interner exceeds u32-addressable capacity");
    value as u32
}

/// Arena-based string interner for efficient string deduplication.
#[derive(Debug, Clone, Default)]
pub struct StringInterner {
    arena: Vec<u8>,
    lookup: U64NoHashMap<SmallVec<[StringId; 1]>>,
    offsets: Vec<(u32, u32)>,
}

impl StringInterner {
    /// Create a new empty interner.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Create an interner with pre-allocated capacity.
    #[must_use]
    pub fn with_capacity(string_bytes: usize, num_strings: usize) -> Self {
        Self {
            arena: Vec::with_capacity(string_bytes),
            lookup: U64NoHashMap::with_capacity_and_hasher(num_strings, rustc_hash::FxBuildHasher),
            offsets: Vec::with_capacity(num_strings),
        }
    }

    /// Intern a byte string, returning its StringId.
    fn intern_bytes(&mut self, s: &[u8]) -> StringId {
        let hash = Self::hash_bytes(s);

        if let Some(ids) = self.lookup.get(&hash) {
            for &id in ids {
                if self.get_bytes(id) == Some(s) {
                    return id;
                }
            }
        }

        // Bound-check every stored value (including the string end) before
        // mutating the arena, so a capacity panic leaves no partial state.
        let start = bounded_offset(self.arena.len());
        let len = bounded_offset(s.len());
        let _end = bounded_offset(start as usize + len as usize);
        let id = StringId::new(bounded_offset(self.offsets.len()));
        self.arena.extend_from_slice(s);
        self.offsets.push((start, len));
        self.lookup.entry(hash).or_default().push(id);
        id
    }

    /// Intern a UTF-8 string. Convenience wrapper around `intern_bytes`.
    #[inline]
    pub fn intern(&mut self, s: &str) -> StringId {
        self.intern_bytes(s.as_bytes())
    }

    /// Get the StringId for a byte string without interning it.
    pub fn get_bytes_id(&self, s: &[u8]) -> Option<StringId> {
        let hash = Self::hash_bytes(s);
        if let Some(ids) = self.lookup.get(&hash) {
            for &id in ids {
                if self.get_bytes(id) == Some(s) {
                    return Some(id);
                }
            }
        }
        None
    }

    /// Get the StringId for a UTF-8 string without interning it.
    #[inline]
    pub fn get_id(&self, s: &str) -> Option<StringId> {
        self.get_bytes_id(s.as_bytes())
    }

    /// Get the raw bytes for a StringId.
    ///
    /// The range check lives here and not only at interning time: `get` is
    /// public and returns `Option`, so a stale or foreign handle must be a
    /// recoverable miss. Indexing `offsets` directly would panic on a handle
    /// this interner never issued, and would abort the caller instead of
    /// letting it drop the entry.
    fn get_bytes(&self, id: StringId) -> Option<&[u8]> {
        let (start, len) = *self.offsets.get(usize::try_from(id.0).ok()?)?;
        self.arena.get(start as usize..(start as usize + len as usize))
    }

    /// Get the string for a StringId, if it's valid UTF-8.
    pub fn get(&self, id: StringId) -> Option<&str> {
        self.get_bytes(id).and_then(|b| std::str::from_utf8(b).ok())
    }

    /// Number of interned strings.
    #[inline]
    pub fn len(&self) -> usize {
        self.offsets.len()
    }

    /// Check if the interner is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.offsets.is_empty()
    }

    /// Compute FxHash of a byte slice.
    #[inline]
    fn hash_bytes(s: &[u8]) -> u64 {
        let mut hasher = FxHasher::default();
        s.hash(&mut hasher);
        hasher.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_interning() {
        let mut interner = StringInterner::new();
        let id1 = interner.intern("src");
        let id2 = interner.intern("lib");
        let id3 = interner.intern("src");
        assert_eq!(id1, id3);
        assert_ne!(id1, id2);
        assert_eq!(interner.get(id1), Some("src"));
        assert_eq!(interner.len(), 2);
    }

    #[test]
    fn test_bytes_interning() {
        let mut interner = StringInterner::new();
        let id1 = interner.intern_bytes(b"hello");
        assert_eq!(interner.get(id1), Some("hello"));
    }

    #[test]
    fn test_get_id() {
        let mut interner = StringInterner::new();
        let id_src = interner.intern("src");
        assert_eq!(interner.get_id("src"), Some(id_src));
        assert_eq!(interner.get_id("nonexistent"), None);
    }

    #[test]
    fn bounded_offset_passes_in_range_values_through() {
        assert_eq!(bounded_offset(0), 0);
        assert_eq!(bounded_offset(42), 42);
        assert_eq!(bounded_offset(u32::MAX as usize), u32::MAX);
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    #[should_panic(expected = "string interner exceeds u32-addressable capacity")]
    fn bounded_offset_fails_loud_past_u32_capacity() {
        let _ = bounded_offset(u32::MAX as usize + 1);
    }

    #[test]
    fn stale_handle_is_a_miss_not_a_panic() {
        // `get` is public and returns `Option`, so a handle this interner
        // never issued must resolve to `None`. Indexing the offset table
        // directly panicked here instead of reporting the miss.
        let interner = StringInterner::new();
        let never_issued = StringId::new(u32::MAX);
        assert_eq!(interner.get(never_issued), None);

        let mut populated = StringInterner::new();
        let issued = populated.intern("src");
        let beyond_len = StringId::new(issued.as_u32() + 1);
        assert_eq!(populated.get(beyond_len), None, "handle past the offset table must miss");
        assert_eq!(populated.get(issued), Some("src"), "live handle must still resolve");
    }

    #[test]
    fn intern_round_trip_matches_oracle_over_generated_strings() {
        // Deterministic LCG corpus (the commons crate has no proptest
        // dependency); the oracle is plain content equality: same content
        // means same id, every issued handle round-trips, and the first
        // unissued handle misses.
        let alphabet: Vec<char> = "abcXYZ019 _-/\u{00e9}\u{4e2d}\u{1f600}".chars().collect();
        let mut state = 0x853c_49e6usize;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut interner = StringInterner::new();
        let mut oracle: Vec<(String, StringId)> = Vec::new();
        for _ in 0..500 {
            let len = next() % 41;
            let mut s = String::with_capacity(len);
            for _ in 0..len {
                s.push(alphabet[next() % alphabet.len()]);
            }
            let id = interner.intern(&s);
            assert_eq!(interner.get(id), Some(s.as_str()), "round trip for {s:?}");
            assert_eq!(interner.get_id(&s), Some(id), "lookup for {s:?}");
            match oracle.iter().find(|(known, _)| *known == s) {
                Some((_, known_id)) => assert_eq!(id, *known_id, "dedup for {s:?}"),
                None => oracle.push((s, id)),
            }
        }
        assert_eq!(interner.len(), oracle.len());
        assert!(!oracle.is_empty());
        for (s, id) in &oracle {
            assert_eq!(interner.get(*id), Some(s.as_str()));
        }
        let next_unissued = StringId::new(bounded_offset(interner.len()));
        assert_eq!(interner.get(next_unissued), None);
    }
}
