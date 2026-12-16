use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;

/// Small per-renderer LRU. Hits need one lookup. Only a full cache miss
/// scans for an eviction, keeping the common path free of list allocations.
pub struct TextCache<K, V, const LIMIT: usize> {
    entries: HashMap<K, (u64, V)>,
    clock: u64,
}

impl<K, V, const LIMIT: usize> Default for TextCache<K, V, LIMIT> {
    fn default() -> Self {
        assert!(LIMIT > 0);
        Self {
            entries: HashMap::new(),
            clock: 0,
        }
    }
}

impl<K: Hash + Eq, V, const LIMIT: usize> TextCache<K, V, LIMIT> {
    pub fn get_mut<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
    {
        let (stamp, value) = self.entries.get_mut(key)?;
        self.clock = self.clock.wrapping_add(1);
        *stamp = self.clock;
        Some(value)
    }

    pub fn insert(&mut self, key: K, value: V) {
        if self.entries.len() == LIMIT
            && !self.entries.contains_key(&key)
            && let Some(oldest) = self.entries.values().map(|v| v.0).min()
        {
            self.entries.retain(|_, (stamp, _)| *stamp != oldest);
        }
        self.clock = self.clock.wrapping_add(1);
        self.entries.insert(key, (self.clock, value));
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_and_replacements_keep_the_hot_entry() {
        let mut cache = TextCache::<String, u32, 2>::default();
        cache.insert("a".into(), 1);
        cache.insert("b".into(), 2);
        assert_eq!(cache.get_mut("a").copied(), Some(1));
        cache.insert("c".into(), 3);
        assert_eq!(cache.get_mut("b"), None);
        cache.insert("a".into(), 4);
        assert_eq!(cache.get_mut("c").copied(), Some(3));
        assert_eq!(cache.get_mut("a").copied(), Some(4));
        cache.clear();
        assert_eq!(cache.get_mut("a"), None);
    }
}
