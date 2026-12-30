//! Symbols belong to one state. Only the original strings enter payloads,
//! node IDs, stored generations and user reports.

use std::num::NonZeroU32;
use std::sync::Arc;

use super::{Key, NodeId};
use elench_core::ordered_index::OrderedIndex;

type Symbol = NonZeroU32;
const PAGE: usize = 256;
type OutputPage = [Option<(Symbol, Option<Symbol>)>; PAGE];

#[derive(Clone, Default)]
struct Pool {
    by_text: OrderedIndex<Arc<str>, Symbol>,
    by_id: OrderedIndex<Symbol, Arc<str>>,
    count: u32,
}

impl Pool {
    fn get(&self, text: &str) -> Option<Symbol> {
        self.by_text.get_borrowed(text).copied()
    }

    fn intern(&mut self, text: &str) -> Symbol {
        if let Some(id) = self.get(text) {
            return id;
        }
        // Each graph node contributes at most one string to each pool.
        // The graph itself has at most u32::MAX nodes.
        self.count += 1;
        let id = Symbol::new(self.count).expect("symbol count must be positive");
        let shared: Arc<str> = text.into();
        self.by_text.insert(Arc::clone(&shared), id);
        self.by_id.insert(id, shared);
        id
    }

    fn text(&self, id: Symbol) -> &str {
        self.by_id.get(&id).expect("a stored key has a symbol")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum IndexKey {
    Field(Symbol, Symbol, Symbol),
    Rows(Symbol),
    Output(Symbol, Option<Symbol>),
}

#[derive(Clone, Default)]
pub(super) struct CurrentIndex {
    names: Pool,
    records: Pool,
    fields: Pool,
    entries: OrderedIndex<IndexKey, NodeId>,
    // Positions are local to the graph. Only pages with outputs need slots.
    outputs: Arc<Vec<Option<Arc<OutputPage>>>>,
}

impl CurrentIndex {
    pub(super) fn resolve(&self, key: &Key) -> Option<IndexKey> {
        Some(match key {
            Key::Field {
                document,
                record,
                field,
            } => IndexKey::Field(
                self.names.get(document)?,
                self.records.get(record)?,
                self.fields.get(field)?,
            ),
            Key::Rows { document } => IndexKey::Rows(self.names.get(document)?),
            Key::Output { name, arg } => IndexKey::Output(
                self.names.get(name)?,
                match arg {
                    Some(arg) => Some(self.records.get(arg)?),
                    None => None,
                },
            ),
        })
    }

    pub(super) fn get(&self, key: &Key) -> Option<&NodeId> {
        self.entries.get(&self.resolve(key)?)
    }

    pub(super) fn intern(&mut self, key: &Key) -> IndexKey {
        match key {
            Key::Field {
                document,
                record,
                field,
            } => IndexKey::Field(
                self.names.intern(document),
                self.records.intern(record),
                self.fields.intern(field),
            ),
            Key::Rows { document } => IndexKey::Rows(self.names.intern(document)),
            Key::Output { name, arg } => IndexKey::Output(
                self.names.intern(name),
                arg.as_ref().map(|arg| self.records.intern(arg)),
            ),
        }
    }

    pub(super) fn lookup(&self, key: IndexKey) -> Option<NodeId> {
        self.entries.get(&key).copied()
    }

    pub(super) fn output_key(&self, position: usize) -> Option<IndexKey> {
        let page = self.outputs.get(position / PAGE)?.as_ref()?;
        let (name, arg) = page[position % PAGE]?;
        Some(IndexKey::Output(name, arg))
    }

    fn remember(&mut self, key: IndexKey, position: usize) {
        if let IndexKey::Output(name, arg) = key {
            let pages = Arc::make_mut(&mut self.outputs);
            let i = position / PAGE;
            if i >= pages.len() {
                pages.resize(i + 1, None);
            }
            let page = pages[i].get_or_insert_with(|| Arc::new([None; PAGE]));
            Arc::make_mut(page)[position % PAGE] = Some((name, arg));
        }
    }

    pub(super) fn put(&mut self, key: IndexKey, id: NodeId, position: usize) -> Option<NodeId> {
        self.remember(key, position);
        self.entries.insert(key, id)
    }

    pub(super) fn insert(&mut self, key: &Key, id: NodeId, position: usize) -> Option<NodeId> {
        let key = self.intern(key);
        self.put(key, id, position)
    }

    pub(super) fn replace_many(&mut self, first: usize, updates: &mut Vec<(IndexKey, NodeId)>) {
        // The graph appends in calculation order. The index sorts the
        // updates by key, so keep the position mapping before that sort.
        for (offset, &(key, _)) in updates.iter().enumerate() {
            self.remember(key, first + offset);
        }
        self.entries.replace_many(updates);
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &NodeId> {
        self.entries.values()
    }

    pub(super) fn documents(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().filter_map(|key| match key {
            IndexKey::Rows(doc) => Some(self.names.text(*doc)),
            _ => None,
        })
    }

    pub(super) fn output_keys(&self) -> impl Iterator<Item = Key> + '_ {
        self.entries.keys().filter_map(|key| match key {
            IndexKey::Output(name, arg) => Some(Key::output(
                self.names.text(*name),
                arg.map(|s| self.records.text(s)),
            )),
            _ => None,
        })
    }

    pub(super) fn document_fields<'a>(&'a self, name: &'a str) -> impl Iterator<Item = Key> + 'a {
        self.document_entries(name)
            .map(move |(record, field, _)| Key::field(name, record, field))
    }

    /// The record, the field and the present node of each field of a document.
    pub(super) fn document_entries(
        &self,
        name: &str,
    ) -> impl Iterator<Item = (&str, &str, NodeId)> {
        let wanted = self.names.get(name);
        self.entries.iter().filter_map(move |(key, id)| match *key {
            IndexKey::Field(doc, record, field) if Some(doc) == wanted => {
                Some((self.records.text(record), self.fields.text(field), *id))
            }
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_are_shared_but_misses_and_forks_do_not_extend_the_parent() {
        let mut index = CurrentIndex::default();
        for n in 0..300 {
            let id = n.to_string();
            let value = NodeId::from_bytes([1; 32]);
            index.insert(&Key::field("data", &id, "amount"), value, 2 * n);
            index.insert(&Key::output("data", Some(&id)), value, 2 * n + 1);
        }
        assert_eq!(
            (index.names.count, index.records.count, index.fields.count),
            (1, 300, 1)
        );
        assert!(index.get(&Key::output("data", Some("missing"))).is_none());
        assert_eq!(index.records.count, 300);
        let mut fork = index.clone();
        fork.insert(
            &Key::field("other", "extra", "note"),
            NodeId::from_bytes([2; 32]),
            601,
        );
        assert_eq!(index.document_fields("other").count(), 0);
        assert_eq!(fork.document_fields("data").count(), 300);
        assert_eq!(
            (fork.names.count, fork.records.count, fork.fields.count),
            (2, 301, 2)
        );
        assert_eq!(index.records.count, 300);
        let id = index.records.get("42").unwrap();
        assert!(Arc::ptr_eq(
            index.records.by_id.get(&id).unwrap(),
            fork.records.by_id.get(&id).unwrap()
        ));
    }

    #[test]
    fn key_variants_and_unicode_are_distinct() {
        let keys = [
            Key::output("имя", None),
            Key::output("имя", Some("")),
            Key::output("имя", Some("é")),
            Key::output("имя", Some("e\u{301}")),
            Key::field("имя", "é", "имя"),
            Key::rows("имя"),
        ];
        let mut index = CurrentIndex::default();
        for (i, k) in keys.iter().enumerate() {
            let id = NodeId::from_bytes([u8::try_from(i).unwrap(); 32]);
            assert!(index.insert(k, id, i).is_none());
        }
        for (i, k) in keys.iter().enumerate() {
            assert_eq!(
                index.get(k).unwrap().as_bytes()[0],
                u8::try_from(i).unwrap()
            );
        }
    }

    #[test]
    fn positions_survive_copy_on_write_and_a_different_key_order() {
        let mut index = CurrentIndex::default();
        let first = Key::output("amount", Some("a"));
        let second = Key::output("amount", Some("b"));
        index.insert(&first, NodeId::from_bytes([1; 32]), PAGE - 1);
        index.insert(&second, NodeId::from_bytes([2; 32]), PAGE);
        let before = index.clone();
        let a = index.resolve(&first).unwrap();
        let b = index.resolve(&second).unwrap();
        index.replace_many(
            PAGE + 1,
            &mut vec![
                (b, NodeId::from_bytes([3; 32])),
                (a, NodeId::from_bytes([4; 32])),
            ],
        );
        assert_eq!(before.output_key(PAGE - 1), Some(a));
        assert_eq!(before.output_key(PAGE + 1), None);
        assert_eq!(index.output_key(PAGE + 1), Some(b));
        assert_eq!(index.output_key(PAGE + 2), Some(a));
        assert_eq!(index.lookup(a), Some(NodeId::from_bytes([4; 32])));
    }
}
