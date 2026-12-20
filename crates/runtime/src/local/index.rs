//! Symbols belong to one state. Only the original strings enter payloads,
//! node IDs, stored generations and user reports.

use std::num::NonZeroU32;
use std::sync::Arc;

use super::{Key, NodeId};
use elench_core::ordered_index::OrderedIndex;

type Symbol = NonZeroU32;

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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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

    pub(super) fn insert(&mut self, key: &Key, id: NodeId) -> Option<NodeId> {
        let key = match key {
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
        };
        self.entries.insert(key, id)
    }

    pub(super) fn replace_many(&mut self, updates: &mut Vec<(IndexKey, NodeId)>) {
        self.entries.replace_many(updates);
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &NodeId> {
        self.entries.values()
    }

    pub(super) fn document_fields<'a>(&'a self, name: &'a str) -> impl Iterator<Item = Key> + 'a {
        let wanted = self.names.get(name);
        self.entries.keys().filter_map(move |key| match *key {
            IndexKey::Field(doc, record, field) if Some(doc) == wanted => Some(Key::field(
                name,
                self.records.text(record),
                self.fields.text(field),
            )),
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
            index.insert(&Key::field("data", &id, "amount"), value);
            index.insert(&Key::output("data", Some(&id)), value);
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
            assert!(index.insert(k, id).is_none());
        }
        for (i, k) in keys.iter().enumerate() {
            assert_eq!(
                index.get(k).unwrap().as_bytes()[0],
                u8::try_from(i).unwrap()
            );
        }
    }
}
