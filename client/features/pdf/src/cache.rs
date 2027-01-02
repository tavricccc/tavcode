//! Bounded page render cache with both page-count and byte-budget eviction.
//!
//! Evicts pages furthest from the current visible window first (breaking ties by oldest use) so
//! scrolling never runs unbounded in RAM while nearby pages stay warm.

use rustc_hash::FxHashMap;

/// Default maximum rendered pages retained per open PDF document.
pub const MAX_CACHED_PAGES: usize = 12;
/// Default maximum estimated decoded pixel bytes retained per open PDF document (48 MiB).
pub const MAX_CACHE_BYTES: usize = 48 * 1024 * 1024;

/// One cached rendered page entry.
pub struct CacheEntry<T> {
    pub payload: T,
    pub size_px: [u32; 2],
    pub bytes: usize,
    pub last_used: u64,
}

/// Bounded render cache keyed by 0-based page index.
pub struct PageCache<T> {
    entries: FxHashMap<usize, CacheEntry<T>>,
    total_bytes: usize,
    seq: u64,
    max_pages: usize,
    max_bytes: usize,
}

impl<T> Default for PageCache<T> {
    fn default() -> Self {
        Self::new(MAX_CACHED_PAGES, MAX_CACHE_BYTES)
    }
}

impl<T> PageCache<T> {
    pub fn new(max_pages: usize, max_bytes: usize) -> Self {
        Self {
            entries: FxHashMap::default(),
            total_bytes: 0,
            seq: 0,
            max_pages: max_pages.max(1),
            max_bytes: max_bytes.max(1),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn get(&self, page: usize) -> Option<&CacheEntry<T>> {
        self.entries.get(&page)
    }

    pub fn values(&self) -> impl Iterator<Item = &CacheEntry<T>> {
        self.entries.values()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&usize, &mut CacheEntry<T>)> {
        self.entries.iter_mut()
    }

    pub fn touch(&mut self, page: usize) {
        self.seq = self.seq.wrapping_add(1);
        if let Some(entry) = self.entries.get_mut(&page) {
            entry.last_used = self.seq;
        }
    }

    /// Inserts or replaces `page`, enforcing both page-count and byte-budget caps and returning
    /// any displaced/evicted payloads so the caller can drop them off the UI thread.
    pub fn insert(
        &mut self,
        page: usize,
        payload: T,
        size_px: [u32; 2],
        bytes: usize,
        visible: Option<(usize, usize)>,
    ) -> Vec<T> {
        let mut evicted = Vec::new();
        self.seq = self.seq.wrapping_add(1);
        if let Some(old) = self.entries.insert(
            page,
            CacheEntry { payload, size_px, bytes, last_used: self.seq },
        ) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
            evicted.push(old.payload);
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        evicted.extend(self.evict_to_budget(visible, Some(page)));
        evicted
    }

    /// Evicts entries until both `len() <= max_pages` and `total_bytes() <= max_bytes`
    /// (always keeping at least the most recently protected page so an oversized high-zoom page
    /// never evicts itself).
    pub fn evict_to_budget(
        &mut self,
        visible: Option<(usize, usize)>,
        protect: Option<usize>,
    ) -> Vec<T> {
        let mut evicted = Vec::new();
        while self.entries.len() > 1
            && (self.entries.len() > self.max_pages || self.total_bytes > self.max_bytes)
        {
            let victim = self.pick_victim(visible, protect);
            let Some(victim) = victim else { break };
            if let Some(old) = self.entries.remove(&victim) {
                self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
                evicted.push(old.payload);
            }
        }
        evicted
    }

    /// Evicts all pages outside `[keep_from, keep_to)` (used on window rest / background reclaim).
    pub fn evict_outside(&mut self, keep_from: usize, keep_to: usize) -> Vec<T> {
        let victims: Vec<usize> = self
            .entries
            .keys()
            .copied()
            .filter(|&p| p < keep_from || p >= keep_to)
            .collect();
        let mut evicted = Vec::with_capacity(victims.len());
        for p in victims {
            if let Some(old) = self.entries.remove(&p) {
                self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
                evicted.push(old.payload);
            }
        }
        evicted
    }

    /// Clears every entry and returns all displaced payloads.
    pub fn clear(&mut self) -> Vec<T> {
        self.total_bytes = 0;
        self.entries.drain().map(|(_, e)| e.payload).collect()
    }

    fn pick_victim(&self, visible: Option<(usize, usize)>, protect: Option<usize>) -> Option<usize> {
        let mut best: Option<(usize, usize, u64)> = None;
        for (&page, entry) in &self.entries {
            if protect == Some(page) {
                continue;
            }
            let dist = match visible {
                Some((from, to)) if from < to => {
                    if page < from {
                        from - page
                    } else if page >= to {
                        page - to + 1
                    } else {
                        0
                    }
                }
                _ => 1,
            };
            let replace = match best {
                None => true,
                Some((_, best_dist, best_used)) => {
                    dist > best_dist || (dist == best_dist && entry.last_used < best_used)
                }
            };
            if replace {
                best = Some((page, dist, entry.last_used));
            }
        }
        best.map(|(page, _, _)| page)
    }
}

/// Estimates uncompressed RGBA8 byte footprint of a `[w, h]` bitmap.
pub fn estimated_rgba_bytes(size_px: [u32; 2]) -> usize {
    (size_px[0] as usize)
        .saturating_mul(size_px[1] as usize)
        .saturating_mul(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_furthest_page_when_page_limit_exceeded() {
        let mut cache = PageCache::new(3, 1024 * 1024);
        assert!(cache.insert(0, "p0", [100, 100], 100, Some((0, 3))).is_empty());
        assert!(cache.insert(1, "p1", [100, 100], 100, Some((0, 3))).is_empty());
        assert!(cache.insert(2, "p2", [100, 100], 100, Some((0, 3))).is_empty());
        // Scroll down to pages 2..5 and insert page 4; page 0 is furthest (dist 2).
        let evicted = cache.insert(4, "p4", [100, 100], 100, Some((2, 5)));
        assert_eq!(evicted, vec!["p0"]);
        assert_eq!(cache.len(), 3);
        assert!(cache.get(0).is_none());
        assert!(cache.get(4).is_some());
    }

    #[test]
    fn evicts_by_byte_budget_even_below_page_count_cap() {
        let mut cache = PageCache::new(10, 500);
        assert!(cache.insert(0, 0usize, [10, 10], 200, Some((0, 2))).is_empty());
        assert!(cache.insert(1, 1usize, [10, 10], 200, Some((0, 2))).is_empty());
        // Inserting a 300-byte page at index 2 with visible (1, 3) pushes total to 700 > 500.
        let evicted = cache.insert(2, 2usize, [10, 10], 300, Some((1, 3)));
        assert_eq!(evicted, vec![0]);
        assert_eq!(cache.total_bytes(), 500);
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn protects_visible_window_when_evicting_offscreen_pages() {
        let mut cache = PageCache::new(2, 1000);
        cache.insert(10, 10, [10, 10], 100, Some((10, 12)));
        cache.insert(11, 11, [10, 10], 100, Some((10, 12)));
        // Touch page 0 while visible is still (10, 12): page 0 is offscreen, but newly protected;
        // inserting page 12 with visible (10, 13) should evict offscreen page 0 first.
        let _ = cache.insert(0, 0, [10, 10], 100, Some((10, 12)));
        let evicted = cache.insert(12, 12, [10, 10], 100, Some((10, 13)));
        assert_eq!(evicted, vec![0]);
    }

    #[test]
    fn replacing_same_page_updates_byte_accounting_and_returns_old_payload() {
        let mut cache = PageCache::new(4, 1000);
        assert!(cache.insert(1, "low", [100, 100], 200, Some((0, 2))).is_empty());
        let evicted = cache.insert(1, "high", [200, 200], 600, Some((0, 2)));
        assert_eq!(evicted, vec!["low"]);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.total_bytes(), 600);
        assert_eq!(cache.get(1).map(|e| e.payload), Some("high"));
    }

    #[test]
    fn evict_outside_retains_active_pages_on_rest() {
        let mut cache = PageCache::new(8, 4096);
        for i in 0..5 {
            cache.insert(i, i, [10, 10], 100, Some((0, 5)));
        }
        let mut evicted = cache.evict_outside(2, 3);
        evicted.sort_unstable();
        assert_eq!(evicted, vec![0, 1, 3, 4]);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.total_bytes(), 100);
        assert!(cache.get(2).is_some());
    }
}
