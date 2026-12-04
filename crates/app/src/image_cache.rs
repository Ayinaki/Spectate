//! Bounded decoded-image cache with LRU eviction and a retry window for failed
//! downloads. Keeping this generic and clock-free makes the eviction rules
//! testable without GPUI or a network.

use std::collections::HashMap;
use std::time::{Duration, Instant};

struct Entry<T> {
    value: T,
    used: u64,
}

pub struct ImageCache<T> {
    limit: usize,
    retry_after: Duration,
    clock: u64,
    entries: HashMap<String, Entry<T>>,
    loading: HashMap<String, Instant>,
    failed: HashMap<String, Instant>,
}

impl<T> ImageCache<T> {
    pub fn new(limit: usize, retry_after: Duration) -> Self {
        Self {
            limit: limit.max(1),
            retry_after,
            clock: 0,
            entries: HashMap::new(),
            loading: HashMap::new(),
            failed: HashMap::new(),
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    /// Read and mark as most recently used.
    pub fn get(&mut self, key: &str) -> Option<&T> {
        let used = self.tick();
        let entry = self.entries.get_mut(key)?;
        entry.used = used;
        Some(&entry.value)
    }

    /// Reserve a download slot. Returns false when the key is already cached,
    /// already loading, or inside the failed-retry window.
    pub fn begin_load(&mut self, key: String) -> bool {
        if self.entries.contains_key(&key) || self.loading.contains_key(&key) {
            return false;
        }
        if let Some(failed_at) = self.failed.get(&key) {
            if failed_at.elapsed() < self.retry_after {
                return false;
            }
            self.failed.remove(&key);
        }
        self.loading.insert(key, Instant::now());
        true
    }

    /// Store a completed download. A completion for a key removed while it was
    /// in flight is dropped, so switching channels cannot leak old emotes back
    /// into the cache.
    pub fn finish_load(&mut self, key: String, value: T) {
        if self.loading.remove(&key).is_none() {
            return;
        }
        if self.entries.len() >= self.limit
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
        {
            self.entries.remove(&oldest);
        }
        let used = self.tick();
        self.entries.insert(key, Entry { value, used });
    }

    pub fn fail_load(&mut self, key: String) {
        if self.loading.remove(&key).is_some() {
            self.failed.insert(key, Instant::now());
        }
    }

    /// Whether a key finished loading or failed. A key that is still loading or
    /// has never been asked for is not settled.
    pub fn settled(&self, key: &str) -> bool {
        self.entries.contains_key(key) || self.failed.contains_key(key)
    }

    pub fn remove_prefix(&mut self, prefix: &str) {
        self.entries.retain(|key, _| !key.starts_with(prefix));
        self.loading.retain(|key, _| !key.starts_with(prefix));
        self.failed.retain(|key, _| !key.starts_with(prefix));
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn loading_len(&self) -> usize {
        self.loading.len()
    }
}

#[cfg(test)]
mod tests {
    use super::ImageCache;
    use std::time::Duration;

    fn cache() -> ImageCache<u32> {
        ImageCache::new(2, Duration::ZERO)
    }

    fn load(cache: &mut ImageCache<u32>, key: &str, value: u32) {
        assert!(cache.begin_load(key.to_string()));
        cache.finish_load(key.to_string(), value);
    }

    #[test]
    fn evicts_the_least_recently_used_entry() {
        let mut cache = cache();
        load(&mut cache, "a", 1);
        load(&mut cache, "b", 2);
        assert_eq!(cache.get("a"), Some(&1));

        load(&mut cache, "c", 3);

        assert_eq!(cache.get("a"), Some(&1));
        assert_eq!(cache.get("b"), None);
        assert_eq!(cache.get("c"), Some(&3));
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn a_stale_completion_is_dropped_after_removal() {
        let mut cache = cache();
        assert!(cache.begin_load("emote:1".to_string()));
        cache.remove_prefix("emote:");

        cache.finish_load("emote:1".to_string(), 1);

        assert_eq!(cache.get("emote:1"), None);
        assert_eq!(cache.loading_len(), 0);
    }

    #[test]
    fn failed_downloads_retry_after_the_window() {
        let mut cache = cache();
        assert!(cache.begin_load("broken".to_string()));
        cache.fail_load("broken".to_string());
        assert!(cache.begin_load("broken".to_string()));
    }

    #[test]
    fn settled_covers_loaded_and_failed_keys() {
        let mut cache: ImageCache<u32> = ImageCache::new(2, Duration::from_secs(60));
        assert!(!cache.settled("a"));
        assert!(cache.begin_load("a".to_string()));
        assert!(!cache.settled("a"));
        cache.finish_load("a".to_string(), 1);
        assert!(cache.settled("a"));

        assert!(cache.begin_load("b".to_string()));
        cache.fail_load("b".to_string());
        assert!(cache.settled("b"));
        assert!(!cache.settled("c"));
    }

    #[test]
    fn loading_and_failed_keys_are_known() {
        let mut cache: ImageCache<u32> = ImageCache::new(2, Duration::from_secs(60));
        assert!(cache.begin_load("a".to_string()));
        assert!(!cache.begin_load("a".to_string()));
        cache.fail_load("a".to_string());
        assert!(!cache.begin_load("a".to_string()));
    }
}
