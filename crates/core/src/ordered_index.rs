//! Ordered index for the graph and local record keys. Entries can be
//! inserted or updated. Removing a record changes its version in the index.

use std::borrow::Borrow;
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
        self.get_borrowed(key)
    }

    /// Look up a shared string or other owned key without allocating a copy.
    pub fn get_borrowed<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        let page = self
            .boundaries
            .partition_point(|start| start.borrow() <= key);
        let page = self.pages.get(page)?;
        let i = page.binary_search_by(|(k, _)| k.borrow().cmp(key)).ok()?;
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
    /// Replace existing values in key order. Visit each affected page
    /// once. The caller supplies at most one value for each key.
    pub fn replace_many(&mut self, updates: &mut Vec<(K, V)>) {
        updates.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let mut iter = updates.drain(..).peekable();
        while let Some((key, _)) = iter.peek() {
            let i = self.page(key);
            let page = Arc::make_mut(&mut Arc::make_mut(&mut self.pages)[i]);
            let mut start = 0;
            while let Some((key, _)) = iter.peek() {
                if self.boundaries.get(i).is_some_and(|end| key >= end) {
                    break;
                }
                start += page[start..]
                    .binary_search_by(|(k, _)| k.cmp(key))
                    .expect("each update must replace an existing key");
                page[start].1 = iter.next().unwrap().1;
                start += 1;
            }
        }
    }

    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let i = self.page(&key);
        let pages = Arc::make_mut(&mut self.pages);
        if pages.is_empty() {
            pages.push(Arc::new(vec![(key, value)]));
            return None;
        }
        let page = Arc::make_mut(&mut pages[i]);
        let slot = match page.binary_search_by(|(k, _)| k.cmp(&key)) {
            Ok(slot) => return Some(std::mem::replace(&mut page[slot].1, value)),
            Err(slot) => slot,
        };
        if page.len() == LIMIT {
            // Split before insertion so a full page never doubles in size.
            let split = if i == self.boundaries.len() {
                LIMIT
            } else {
                LIMIT / 2
            };
            let next = if slot < split {
                let tail = page.split_off(split - 1);
                page.insert(slot, (key, value));
                tail
            } else {
                let mut tail = page.split_off(split);
                tail.insert(slot - split, (key, value));
                tail
            };
            Arc::make_mut(&mut self.boundaries).insert(i, next[0].0.clone());
            pages.insert(i + 1, Arc::new(next));
        } else {
            if page.len() == page.capacity() && page.len() > LIMIT / 2 {
                page.reserve_exact(LIMIT - page.len());
            }
            page.insert(slot, (key, value));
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

    #[test]
    fn replace_many_changes_only_pages_with_updates() {
        let mut first = OrderedIndex::default();
        for key in 0..(LIMIT * 5) {
            first.insert(key, key);
        }
        let mut second = first.clone();
        let mut updates = (0..(LIMIT * 5))
            .rev()
            .filter(|i| i / LIMIT != 2 && i % 3 != 1)
            .map(|i| (i, i + 1))
            .collect::<Vec<_>>();
        second.replace_many(&mut updates);
        assert!(updates.is_empty());
        assert!(Arc::ptr_eq(&first.pages[2], &second.pages[2]));
        for (k, v) in second.iter() {
            let changed = k / LIMIT != 2 && k % 3 != 1;
            assert_eq!(*v, k + usize::from(changed));
            assert_eq!(first.get(k), Some(k));
        }
    }

    #[test]
    fn splits_do_not_keep_oversized_pages() {
        let mut index = OrderedIndex::default();
        for n in 0..(LIMIT * 10) {
            index.insert(n * 2, n);
        }
        let original = index.clone();
        for n in (0..(LIMIT * 10)).rev() {
            index.insert(n * 2 + 1, n);
        }
        for page in original.pages.iter().chain(index.pages.iter()) {
            assert!(page.capacity() <= LIMIT);
        }
        assert!(index.keys().copied().eq(0..(LIMIT * 20)));
        assert_eq!(original.keys().count(), LIMIT * 10);
    }
}
