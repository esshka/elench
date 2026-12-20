//! Ordered index for the graph and local record keys. Entries can be
//! inserted or updated. Removing a record changes its version in the index.

use std::sync::Arc;

type Page<K, V> = Arc<Vec<(K, V)>>;
const LIMIT: usize = 128;

/// A clone shares its directory and sorted pages. The first write copies
/// the directory of handles and the affected page. Pages never overlap.
#[derive(Clone, Debug)]
pub struct OrderedIndex<K, V> {
    pages: Arc<Vec<Page<K, V>>>,
    // The first key of each page except page zero. Search these keys
    // together instead of loading many distant pages for one lookup.
    boundaries: Arc<Vec<K>>,
}

impl<K, V> Default for OrderedIndex<K, V> {
    fn default() -> Self {
        Self {
            pages: Arc::default(),
            boundaries: Arc::default(),
        }
    }
}

impl<K: Ord, V> OrderedIndex<K, V> {
    fn page(&self, key: &K) -> usize {
        self.boundaries.partition_point(|start| start <= key)
    }

    pub fn get(&self, key: &K) -> Option<&V> {
        let page = self.pages.get(self.page(key))?;
        let i = page.binary_search_by(|(k, _)| k.cmp(key)).ok()?;
        Some(&page[i].1)
    }

    pub fn contains_key(&self, key: &K) -> bool {
        self.get(key).is_some()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.pages
            .iter()
            .flat_map(|page| page.iter().map(|(k, v)| (k, v)))
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.iter().map(|(_, v)| v)
    }
}

impl<K: Ord + Clone, V: Clone> OrderedIndex<K, V> {
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let i = self.page(&key);
        let pages = Arc::make_mut(&mut self.pages);
        if pages.is_empty() {
            pages.push(Arc::new(vec![(key, value)]));
            return None;
        }
        let page = Arc::make_mut(&mut pages[i]);
        match page.binary_search_by(|(k, _)| k.cmp(&key)) {
            Ok(slot) => return Some(std::mem::replace(&mut page[slot].1, value)),
            Err(slot) => page.insert(slot, (key, value)),
        }
        if page.len() > LIMIT {
            // An ordered load can leave the last full page intact.
            let split = if i == self.boundaries.len() {
                LIMIT
            } else {
                LIMIT / 2
            };
            let next = page.split_off(split);
            Arc::make_mut(&mut self.boundaries).insert(i, next[0].0.clone());
            pages.insert(i + 1, Arc::new(next));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn splits_and_updates_preserve_order_and_share_unmodified_pages() {
        let mut map = OrderedIndex::default();
        let mut reference = BTreeMap::new();
        for i in 0..5000 {
            let key = (i * 337) % 4096;
            assert_eq!(map.insert(key, i), reference.insert(key, i));
        }
        let mut other = map.clone();
        assert!(Arc::ptr_eq(&map.pages, &other.pages));
        other.insert(0, -1);
        assert!(!Arc::ptr_eq(&map.pages[0], &other.pages[0]));
        assert!(Arc::ptr_eq(&map.pages[1], &other.pages[1]));
        assert_eq!(other.get(&0), Some(&-1));
        assert!(map.iter().eq(reference.iter()));
        for key in -1..=4096 {
            assert_eq!(map.get(&key), reference.get(&key));
        }
    }

    #[test]
    fn a_split_after_a_clone_changes_only_one_directory() {
        let mut first = OrderedIndex::default();
        for key in (0..4 * LIMIT).step_by(2) {
            first.insert(key, key);
        }
        let mut second = first.clone();
        assert!(Arc::ptr_eq(&first.boundaries, &second.boundaries));
        for key in (1..4 * LIMIT).step_by(2).rev() {
            second.insert(key, key);
        }
        assert!(!Arc::ptr_eq(&first.boundaries, &second.boundaries));
        assert!(first.keys().copied().eq((0..4 * LIMIT).step_by(2)));
        assert!(second.keys().copied().eq(0..4 * LIMIT));
        for key in 0..4 * LIMIT {
            assert_eq!(second.get(&key), Some(&key));
            assert_eq!(first.contains_key(&key), key % 2 == 0);
        }
    }
}
