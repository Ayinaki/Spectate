//! Bounded decoded-image cache with LRU eviction, a byte budget, and a retry
//! window for failed downloads. Keeping this generic and clock-free makes the
//! eviction rules testable without GPUI or a network.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// The most failed keys the cache keeps. A key that nothing asks for again
/// would otherwise hold its entry for the life of the session, so the oldest
/// failure leaves when this fills.
const FAILED_LIMIT: usize = 256;

struct Entry<T> {
    value: T,
    used: u64,
    bytes: usize,
}

pub struct ImageCache<T> {
    limit: usize,
    max_bytes: usize,
    retry_after: Duration,
    clock: u64,
    total_bytes: usize,
    entries: HashMap<String, Entry<T>>,
    loading: HashMap<String, Instant>,
    failed: HashMap<String, Instant>,
    /// Chat images painted in this frame. Eviction takes these last, so a
    /// visible GIF is not dropped and immediately requested again.
    protected: RefCell<HashSet<String>>,
    /// Keys that stay in the cache for the session. Sidebar avatars are small
    /// and keyed by URL; evicting one would put its row back on a letter even
    /// though the image already loaded. Pinned keys still count toward the
    /// byte budget, but not toward the entry limit, so a long follow list
    /// cannot crowd out emote slots.
    pinned: HashSet<String>,
}

impl<T> ImageCache<T> {
    #[cfg(test)]
    pub fn new(limit: usize, retry_after: Duration) -> Self {
        Self::new_with_budget(limit, usize::MAX, retry_after)
    }

    pub fn new_with_budget(limit: usize, max_bytes: usize, retry_after: Duration) -> Self {
        Self {
            limit: limit.max(1),
            max_bytes,
            retry_after,
            clock: 0,
            total_bytes: 0,
            entries: HashMap::new(),
            loading: HashMap::new(),
            failed: HashMap::new(),
            protected: RefCell::new(HashSet::new()),
            pinned: HashSet::new(),
        }
    }

    /// Keep a key in the cache until it is removed explicitly.
    pub fn pin(&mut self, key: &str) {
        self.pinned.insert(key.to_string());
    }

    /// Undo a pin, for a key the cache refused after all.
    pub fn unpin(&mut self, key: &str) {
        self.pinned.remove(key);
    }

    pub fn clear_protected(&self) {
        self.protected.borrow_mut().clear();
    }

    pub fn protect(&self, key: &str) {
        let mut protected = self.protected.borrow_mut();
        if !protected.contains(key) {
            protected.insert(key.to_string());
        }
    }

    /// Whether this image was painted in the current frame. A completion for
    /// one can repaint immediately instead of waiting for the poll.
    pub fn is_protected(&self, key: &str) -> bool {
        self.protected.borrow().contains(key)
    }

    fn evictable_count(&self) -> usize {
        self.entries
            .keys()
            .filter(|key| !self.pinned.contains(*key))
            .count()
    }

    fn tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    /// Read without touching the LRU order, for render paths that only have a
    /// shared reference.
    pub fn peek(&self, key: &str) -> Option<&T> {
        self.entries.get(key).map(|entry| &entry.value)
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

    /// Store a completed download without charging the byte budget.
    #[cfg(test)]
    pub fn finish_load(&mut self, key: String, value: T) {
        let _ = self.finish_load_weighted(key, value, 0);
    }

    /// Store a completed download and charge its decoded size to the budget.
    /// A completion for a key removed while it was in flight is dropped.
    /// Returns every value the insert displaced, including a replaced old
    /// entry and each LRU victim, so the caller can release its GPU tile.
    #[must_use = "the removed images must be released to App::drop_image"]
    pub fn finish_load_weighted(&mut self, key: String, value: T, bytes: usize) -> Vec<T> {
        let mut removed = Vec::new();
        if self.loading.remove(&key).is_none() {
            return removed;
        }
        if bytes > self.max_bytes {
            self.remember_failure(key);
            return removed;
        }

        if let Some(old) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
            removed.push(old.value);
        }

        let pinned_key = self.pinned.contains(&key);
        loop {
            let too_many = !pinned_key && self.evictable_count() >= self.limit;
            let too_large = self.total_bytes.saturating_add(bytes) > self.max_bytes;
            if !too_many && !too_large {
                break;
            }
            let Some(oldest) = self.evict_candidate() else {
                // Every cached frame is on screen or pinned. Dropping this
                // completion keeps the visible set stable instead of evicting
                // one visible frame so the row can request it again in a
                // cycle.
                self.remember_failure(key);
                return removed;
            };
            self.protected.borrow_mut().remove(&oldest);
            if let Some(old) = self.entries.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
                removed.push(old.value);
            }
        }

        let used = self.tick();
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.insert(key, Entry { value, used, bytes });
        removed
    }

    /// The least recently used entry that may be evicted. Protected frames
    /// and pinned keys are never victims; `finish_load_weighted` rejects the
    /// load when none is left.
    fn evict_candidate(&self) -> Option<String> {
        let protected = self.protected.borrow();
        self.entries
            .iter()
            .filter(|(key, _)| !protected.contains(*key) && !self.pinned.contains(*key))
            .min_by_key(|(_, entry)| entry.used)
            .map(|(key, _)| key.clone())
    }

    /// Drop a cached image and any pending work for it, returning the image
    /// so its GPU tile can be released. A decode that is already running
    /// finishes without an entry and is discarded.
    #[must_use = "the removed image must be released to App::drop_image"]
    pub fn remove(&mut self, key: &str) -> Option<T> {
        self.loading.remove(key);
        self.failed.remove(key);
        self.protected.borrow_mut().remove(key);
        self.pinned.remove(key);
        let entry = self.entries.remove(key)?;
        self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
        Some(entry.value)
    }

    pub fn fail_load(&mut self, key: String) {
        if self.loading.remove(&key).is_some() {
            self.remember_failure(key);
        }
    }

    /// Clear a failure record so one immediate retry can reserve the key.
    /// Every failure after that keeps the normal retry window.
    pub fn retry_failure(&mut self, key: &str) {
        self.failed.remove(key);
    }

    /// Remember a failed key for its retry window, keeping the map bounded.
    /// The oldest failure leaves first: a key nothing asked for again is the
    /// one least likely to be asked for later.
    fn remember_failure(&mut self, key: String) {
        if self.failed.len() >= FAILED_LIMIT && !self.failed.contains_key(&key) {
            let oldest = self
                .failed
                .iter()
                .min_by_key(|(_, failed_at)| **failed_at)
                .map(|(oldest, _)| oldest.clone());
            if let Some(oldest) = oldest {
                self.failed.remove(&oldest);
            }
        }
        self.failed.insert(key, Instant::now());
    }

    /// Whether a key finished loading or failed. A key that is still loading or
    /// has never been asked for is not settled.
    pub fn settled(&self, key: &str) -> bool {
        self.entries.contains_key(key) || self.failed.contains_key(key)
    }

    /// Whether a key failed and holds no image. A key that later loads is not
    /// failed, and a key still waiting for its first attempt is not either.
    pub fn failed(&self, key: &str) -> bool {
        self.failed.contains_key(key) && !self.entries.contains_key(key)
    }

    /// Whether a failed key is past its retry window, so a visible row may ask
    /// for it again.
    pub fn retry_ready(&self, key: &str) -> bool {
        self.failed
            .get(key)
            .is_some_and(|failed_at| failed_at.elapsed() >= self.retry_after)
    }

    /// Whether a download is in flight for this key.
    pub fn is_loading(&self, key: &str) -> bool {
        self.loading.contains_key(key)
    }

    /// Forget failed records for one key prefix without touching cached
    /// images or downloads. A channel switch keeps its decoded emotes but an
    /// image that failed gets a fresh attempt on the next channel.
    pub fn clear_failures_prefix(&mut self, prefix: &str) {
        self.failed.retain(|key, _| !key.starts_with(prefix));
    }

    #[must_use = "the removed images must be released to App::drop_image"]
    pub fn remove_prefix(&mut self, prefix: &str) -> Vec<T> {
        let removed: Vec<String> = self
            .entries
            .keys()
            .filter(|key| key.starts_with(prefix))
            .cloned()
            .collect();
        let mut values = Vec::with_capacity(removed.len());
        for key in removed {
            if let Some(entry) = self.entries.remove(&key) {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
                values.push(entry.value);
            }
        }
        self.loading.retain(|key, _| !key.starts_with(prefix));
        self.failed.retain(|key, _| !key.starts_with(prefix));
        self.protected
            .borrow_mut()
            .retain(|key| !key.starts_with(prefix));
        self.pinned.retain(|key| !key.starts_with(prefix));
        values
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn failed_count(&self) -> usize {
        self.failed.len()
    }

    #[cfg(test)]
    pub fn loading_count(&self) -> usize {
        self.loading.len()
    }

    #[cfg(test)]
    fn total_bytes(&self) -> usize {
        self.total_bytes
    }
}

/// The cap on concurrent image downloads and decodes.
///
/// One slot covers a download and its decode, so the cap is also the peak of
/// decoded bytes in flight. The count lives here instead of in the shell so
/// the rule can be tested without GPUI: a slot is taken before a load starts
/// and given back by the completion, whether it succeeded or failed. A
/// completion that skipped the failure path would leave the chat at the cap
/// with nothing loading.
pub struct DecodeSlots {
    max: usize,
    in_flight: usize,
}

impl DecodeSlots {
    pub fn new(max: usize) -> Self {
        Self {
            max: max.max(1),
            in_flight: 0,
        }
    }

    /// Take a slot. False when every slot is busy, and nothing is taken.
    pub fn acquire(&mut self) -> bool {
        if self.is_full() {
            return false;
        }
        self.in_flight += 1;
        true
    }

    /// Give a slot back. A completion reported twice cannot open more slots
    /// than `max`, so a duplicate release cannot overrun the cap.
    pub fn release(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    pub fn is_full(&self) -> bool {
        self.in_flight >= self.max
    }

    #[cfg(test)]
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }
}

/// The start of every frame in one animated image, so a paint finds its frame
/// by binary search instead of summing every delay for every visible copy.
pub struct FrameTiming {
    starts: Vec<std::time::Duration>,
    total: std::time::Duration,
}

impl FrameTiming {
    pub fn new(frame_count: usize, mut delay: impl FnMut(usize) -> std::time::Duration) -> Self {
        let mut starts = Vec::with_capacity(frame_count);
        let mut total = std::time::Duration::ZERO;
        for index in 0..frame_count {
            starts.push(total);
            total += delay(index);
        }
        Self { starts, total }
    }

    /// The frame showing at `elapsed`, wrapping at the end of the cycle. A
    /// zero length frame is skipped, as the old linear scan did.
    pub fn frame_at(&self, elapsed: std::time::Duration) -> usize {
        if self.starts.len() <= 1 || self.total.is_zero() {
            return 0;
        }
        let phase = elapsed.as_nanos() % self.total.as_nanos();
        self.starts
            .partition_point(|start| start.as_nanos() <= phase)
            .saturating_sub(1)
    }

    /// The time until the current frame ends. A zero length frame would ask
    /// for another wake in a loop, so it waits a millisecond.
    pub fn next_delay(&self, elapsed: std::time::Duration) -> Option<std::time::Duration> {
        if self.starts.len() <= 1 || self.total.is_zero() {
            return None;
        }
        let phase = elapsed.as_nanos() % self.total.as_nanos();
        let index = self.frame_at(elapsed);
        let end = self
            .starts
            .get(index + 1)
            .map_or(self.total.as_nanos(), |start| start.as_nanos());
        Some(std::time::Duration::from_nanos(
            end.saturating_sub(phase).max(1_000_000) as u64,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{DecodeSlots, FAILED_LIMIT, FrameTiming, ImageCache};
    use std::time::{Duration, Instant};

    fn cache() -> ImageCache<u32> {
        ImageCache::new(2, Duration::ZERO)
    }

    fn load(cache: &mut ImageCache<u32>, key: &str, value: u32) {
        assert!(cache.begin_load(key.to_string()));
        cache.finish_load(key.to_string(), value);
    }

    fn load_bytes(cache: &mut ImageCache<u32>, key: &str, value: u32, bytes: usize) {
        assert!(cache.begin_load(key.to_string()));
        let _ = cache.finish_load_weighted(key.to_string(), value, bytes);
    }

    /// The linear scan the paint used to run, kept to compare every frame.
    fn linear_frame(elapsed: Duration, delays: &[Duration]) -> usize {
        let total: Duration = delays.iter().sum();
        if delays.len() <= 1 || total.is_zero() {
            return 0;
        }
        let mut phase = elapsed.as_nanos() % total.as_nanos();
        for (index, delay) in delays.iter().enumerate() {
            let span = delay.as_nanos();
            if phase < span {
                return index;
            }
            phase -= span;
        }
        delays.len() - 1
    }

    #[test]
    fn a_frame_matches_the_linear_scan() {
        let delays = [
            Duration::from_millis(40),
            Duration::from_millis(40),
            Duration::from_millis(20),
        ];
        let timing = FrameTiming::new(delays.len(), |index| delays[index]);

        for offset in (0..=300).step_by(5) {
            let elapsed = Duration::from_millis(offset);
            assert_eq!(
                timing.frame_at(elapsed),
                linear_frame(elapsed, &delays),
                "frame at {offset}ms"
            );
        }
    }

    #[test]
    fn a_zero_length_frame_is_skipped_and_still_gets_a_wake() {
        let timing = FrameTiming::new(3, |index| match index {
            0 => Duration::ZERO,
            1 => Duration::from_millis(40),
            _ => Duration::from_millis(40),
        });
        assert_eq!(timing.frame_at(Duration::ZERO), 1);
        assert_eq!(
            timing.next_delay(Duration::ZERO),
            Some(Duration::from_millis(40))
        );

        let still = FrameTiming::new(1, |_| Duration::from_millis(40));
        assert_eq!(still.frame_at(Duration::from_millis(500)), 0);
        assert_eq!(still.next_delay(Duration::ZERO), None);
    }

    #[test]
    fn rejects_a_visible_set_that_would_evict_itself() {
        let mut cache = ImageCache::new_with_budget(2, 10, Duration::ZERO);
        load_bytes(&mut cache, "visible", 1, 6);
        cache.protect("visible");
        assert!(cache.begin_load("next".to_string()));
        let _ = cache.finish_load_weighted("next".to_string(), 2, 6);

        assert_eq!(cache.get("visible"), Some(&1));
        assert_eq!(cache.get("next"), None);
        assert_eq!(cache.total_bytes(), 6);
    }

    #[test]
    fn visible_entries_are_evicted_after_offscreen_ones() {
        let mut cache = cache();
        load(&mut cache, "visible", 1);
        load(&mut cache, "offscreen", 2);
        cache.protect("visible");

        load(&mut cache, "new", 3);

        assert_eq!(cache.get("visible"), Some(&1));
        assert_eq!(cache.get("offscreen"), None);
        assert_eq!(cache.get("new"), Some(&3));
    }

    #[test]
    fn a_pinned_avatar_survives_eviction_pressure() {
        let mut cache = cache();
        load(&mut cache, "avatar:viewer", 1);
        cache.pin("avatar:viewer");
        load(&mut cache, "emote:visible", 2);
        cache.protect("emote:visible");
        load(&mut cache, "emote:offscreen", 3);

        load(&mut cache, "emote:new", 4);

        assert_eq!(cache.get("avatar:viewer"), Some(&1));
        assert_eq!(cache.get("emote:visible"), Some(&2));
        assert_eq!(cache.get("emote:offscreen"), None);
        assert_eq!(cache.get("emote:new"), Some(&4));
    }

    #[test]
    fn pinned_entries_do_not_take_emote_slots() {
        let mut cache = ImageCache::new_with_budget(3, usize::MAX, Duration::ZERO);
        for index in 0..3 {
            let key = format!("avatar:{index}");
            load(&mut cache, &key, index + 1);
            cache.pin(&key);
        }
        load(&mut cache, "emote:a", 10);
        load(&mut cache, "emote:b", 11);
        load(&mut cache, "emote:c", 12);
        load(&mut cache, "emote:d", 13);

        for index in 0..3 {
            assert!(cache.get(&format!("avatar:{index}")).is_some());
        }
        assert_eq!(cache.get("emote:a"), None);
        assert_eq!(cache.get("emote:b"), Some(&11));
        assert_eq!(cache.get("emote:c"), Some(&12));
        assert_eq!(cache.get("emote:d"), Some(&13));
    }

    #[test]
    fn removing_a_prefixed_key_clears_its_pin() {
        let mut cache = cache();
        load(&mut cache, "avatar:x", 1);
        cache.pin("avatar:x");
        let _ = cache.remove("avatar:x");

        load(&mut cache, "emote:a", 2);
        load(&mut cache, "emote:b", 3);
        assert_eq!(cache.get("emote:a"), Some(&2));
        assert_eq!(cache.get("emote:b"), Some(&3));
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
    fn evicts_until_the_byte_budget_fits() {
        let mut cache = ImageCache::new_with_budget(10, 10, Duration::ZERO);
        load_bytes(&mut cache, "a", 1, 6);
        load_bytes(&mut cache, "b", 2, 6);

        assert_eq!(cache.get("a"), None);
        assert_eq!(cache.get("b"), Some(&2));
        assert_eq!(cache.total_bytes(), 6);
    }

    #[test]
    fn byte_eviction_uses_the_lru_order() {
        let mut cache = ImageCache::new_with_budget(10, 10, Duration::ZERO);
        load_bytes(&mut cache, "a", 1, 6);
        load_bytes(&mut cache, "b", 2, 4);
        assert_eq!(cache.get("a"), Some(&1));

        load_bytes(&mut cache, "c", 3, 4);

        assert_eq!(cache.get("a"), Some(&1));
        assert_eq!(cache.get("b"), None);
        assert_eq!(cache.get("c"), Some(&3));
        assert_eq!(cache.total_bytes(), 10);
    }

    #[test]
    fn drops_a_single_image_larger_than_the_budget() {
        let mut cache = ImageCache::new_with_budget(10, 5, Duration::from_secs(60));
        load_bytes(&mut cache, "huge", 1, 6);

        assert_eq!(cache.get("huge"), None);
        assert_eq!(cache.total_bytes(), 0);
        assert!(cache.settled("huge"));
        assert!(!cache.begin_load("huge".to_string()));
    }

    #[test]
    fn clearing_failures_keeps_cached_images_and_allows_a_new_attempt() {
        let mut cache: ImageCache<u32> = ImageCache::new(4, Duration::from_secs(300));
        load(&mut cache, "emote:good", 1);
        assert!(cache.begin_load("emote:broken".to_string()));
        cache.fail_load("emote:broken".to_string());

        cache.clear_failures_prefix("emote:");

        assert_eq!(cache.get("emote:good"), Some(&1));
        assert!(!cache.settled("emote:broken"));
        assert!(cache.begin_load("emote:broken".to_string()));
    }

    #[test]
    fn removing_a_prefix_releases_its_bytes() {
        let mut cache = ImageCache::new_with_budget(10, 10, Duration::ZERO);
        load_bytes(&mut cache, "emote:a", 1, 4);
        load_bytes(&mut cache, "emote:b", 2, 4);
        let _ = cache.remove_prefix("emote:");

        assert_eq!(cache.total_bytes(), 0);
        load_bytes(&mut cache, "avatar:c", 3, 10);
        assert_eq!(cache.total_bytes(), 10);
    }

    #[test]
    fn a_stale_completion_is_dropped_after_removal() {
        let mut cache = cache();
        assert!(cache.begin_load("emote:1".to_string()));
        let _ = cache.remove_prefix("emote:");

        cache.finish_load("emote:1".to_string(), 1);

        assert_eq!(cache.get("emote:1"), None);
        assert_eq!(cache.loading_count(), 0);
    }

    #[test]
    fn removing_a_key_drops_its_bytes_and_pending_load() {
        let mut cache = ImageCache::new_with_budget(10, 10, Duration::ZERO);
        load_bytes(&mut cache, "a", 1, 6);
        assert!(cache.begin_load("b".to_string()));

        let _ = cache.remove("a");
        let _ = cache.remove("b");

        assert_eq!(cache.get("a"), None);
        assert_eq!(cache.total_bytes(), 0);
        assert_eq!(cache.loading_count(), 0);
        cache.finish_load("b".to_string(), 2);
        assert_eq!(cache.get("b"), None);
    }

    #[test]
    fn a_replaced_image_is_returned_for_release() {
        let mut cache = cache();
        load(&mut cache, "avatar:a", 1);
        // begin_load refuses a key that is already cached, so seed the
        // in-flight token that the defensive replacement branch handles.
        cache.loading.insert("avatar:a".to_string(), Instant::now());

        let replaced = cache.finish_load_weighted("avatar:a".to_string(), 2, 0);

        assert_eq!(replaced, vec![1]);
        assert_eq!(cache.get("avatar:a"), Some(&2));
    }

    #[test]
    fn an_evicted_image_is_returned_for_release() {
        let mut cache = cache();
        load(&mut cache, "a", 1);
        load(&mut cache, "b", 2);
        assert!(cache.begin_load("c".to_string()));

        let evicted = cache.finish_load_weighted("c".to_string(), 3, 0);

        assert_eq!(evicted, vec![1]);
        assert_eq!(cache.get("b"), Some(&2));
        assert_eq!(cache.get("c"), Some(&3));
    }

    #[test]
    fn a_removed_image_is_returned_for_release() {
        let mut cache = cache();
        load(&mut cache, "a", 1);

        assert_eq!(cache.remove("a"), Some(1));
        assert_eq!(cache.remove("a"), None);
    }

    #[test]
    fn a_prefixed_removal_returns_every_image_for_release() {
        let mut cache = ImageCache::new_with_budget(10, 10, Duration::ZERO);
        load(&mut cache, "emote:a", 1);
        load(&mut cache, "emote:b", 2);
        load(&mut cache, "avatar:c", 3);

        let mut removed = cache.remove_prefix("emote:");
        removed.sort_unstable();

        assert_eq!(removed, vec![1, 2]);
        assert_eq!(cache.get("avatar:c"), Some(&3));
    }

    #[test]
    fn the_decode_limit_holds_under_load() {
        let mut slots = DecodeSlots::new(3);
        let mut taken = 0;
        let mut refused = 0;

        for _ in 0..20 {
            if slots.acquire() {
                taken += 1;
            } else {
                refused += 1;
            }
        }

        assert_eq!(taken, 3, "three loads run at once, never more");
        assert_eq!(refused, 17);
        assert_eq!(slots.in_flight(), 3);
        assert!(slots.is_full());
    }

    /// The whole point of the cap: a load that fails has to free its slot, or
    /// three bad downloads stop every later image from loading.
    #[test]
    fn a_failed_load_gives_its_slot_back() {
        let mut slots = DecodeSlots::new(3);
        let mut cache: ImageCache<u32> = ImageCache::new(10, Duration::from_secs(60));

        for index in 0..3 {
            let key = format!("emote:{index}");
            assert!(cache.begin_load(key.clone()));
            assert!(slots.acquire());
        }
        assert!(slots.is_full());

        for index in 0..3 {
            cache.fail_load(format!("emote:{index}"));
            slots.release();
        }

        assert_eq!(cache.loading_count(), 0);
        assert_eq!(slots.in_flight(), 0);
        assert!(cache.begin_load("emote:new".to_string()));
        assert!(slots.acquire());
    }

    #[test]
    fn a_duplicate_release_cannot_open_extra_slots() {
        let mut slots = DecodeSlots::new(3);
        for _ in 0..4 {
            slots.release();
        }
        assert!(!slots.is_full());
        assert!(slots.acquire());
        assert!(slots.acquire());
        assert!(slots.acquire());
        assert!(!slots.acquire());
    }

    #[test]
    fn a_zero_limit_still_allows_one_load() {
        let mut slots = DecodeSlots::new(0);
        assert!(slots.acquire());
        assert!(!slots.acquire());
    }

    #[test]
    fn a_failure_can_be_cleared_for_one_immediate_retry() {
        let mut cache: ImageCache<u32> = ImageCache::new(2, Duration::from_secs(300));
        assert!(cache.begin_load("broken".to_string()));
        cache.fail_load("broken".to_string());
        assert!(!cache.begin_load("broken".to_string()));

        cache.retry_failure("broken");

        assert!(cache.begin_load("broken".to_string()));
        assert!(!cache.settled("broken"));
    }

    #[test]
    fn a_second_failure_waits_for_the_retry_window() {
        let mut cache: ImageCache<u32> = ImageCache::new(2, Duration::from_secs(300));
        assert!(cache.begin_load("broken".to_string()));
        cache.fail_load("broken".to_string());

        // The one immediate retry may reserve the key again.
        cache.retry_failure("broken");
        assert!(cache.begin_load("broken".to_string()));

        // A second failure keeps the normal window instead of looping.
        cache.fail_load("broken".to_string());
        assert!(!cache.begin_load("broken".to_string()));
    }

    #[test]
    fn failed_downloads_retry_after_the_window() {
        let mut cache = cache();
        assert!(cache.begin_load("broken".to_string()));
        cache.fail_load("broken".to_string());
        assert!(cache.begin_load("broken".to_string()));
    }

    #[test]
    fn a_long_session_of_failed_urls_keeps_the_failure_map_bounded() {
        let mut cache: ImageCache<u32> = ImageCache::new(4, Duration::from_secs(300));

        for index in 0..FAILED_LIMIT * 4 {
            let key = format!("avatar:{index}");
            assert!(cache.begin_load(key.clone()));
            cache.fail_load(key);
        }

        assert_eq!(cache.failed_count(), FAILED_LIMIT);
    }

    #[test]
    fn the_oldest_failure_leaves_the_map_and_can_be_tried_again() {
        let mut cache: ImageCache<u32> = ImageCache::new(4, Duration::from_secs(300));
        for index in 0..FAILED_LIMIT {
            let key = format!("avatar:{index}");
            assert!(cache.begin_load(key.clone()));
            cache.fail_load(key);
        }
        std::thread::sleep(Duration::from_millis(2));
        assert!(cache.begin_load("fresh".to_string()));
        cache.fail_load("fresh".to_string());

        assert!(
            !cache.begin_load("fresh".to_string()),
            "the newest failure still waits out its window"
        );
        let retriable = (0..FAILED_LIMIT)
            .filter(|index| cache.begin_load(format!("avatar:{index}")))
            .count();
        assert_eq!(
            retriable, 1,
            "exactly one old failure left the map and can be tried again"
        );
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
    fn is_loading_tracks_the_reserved_key() {
        let mut cache: ImageCache<u32> = ImageCache::new(2, Duration::from_secs(60));
        assert!(!cache.is_loading("a"));
        assert!(cache.begin_load("a".to_string()));
        assert!(cache.is_loading("a"));
        cache.finish_load("a".to_string(), 1);
        assert!(!cache.is_loading("a"));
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
