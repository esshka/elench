//! Nodes keep their positions. Each edge has one entry at each endpoint.

use std::ops::{Index, IndexMut};
use std::sync::Arc;

use smallvec::SmallVec;

use super::{EdgeKind, Node, NodeId, NodeIndex, NodeKind};

pub(super) const PAGE_SIZE: usize = u64::BITS as usize;
// Keep short adjacency lists inside the page. Copying a page should
// not allocate a separate buffer for every one of its vertices.
type Links = SmallVec<[(NodeIndex, EdgeKind); 2]>;

#[derive(Clone, Debug)]
struct Page {
    vertices: Vec<Vertex>,
    dirty: u64,
}

#[derive(Clone, Debug)]
struct Vertex {
    id: NodeId,
    node: Arc<Node>,
    outgoing: Links,
    incoming: Links,
    superseded: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Pages {
    pages: Arc<Vec<Arc<Page>>>,
    len: usize,
}

pub(super) fn mask_indices(page: usize, mut bits: u64) -> impl Iterator<Item = NodeIndex> {
    std::iter::from_fn(move || {
        if bits == 0 {
            return None;
        }
        let offset = bits.trailing_zeros() as usize;
        bits &= bits - 1;
        Some(NodeIndex::new(page * PAGE_SIZE + offset))
    })
}

impl Pages {
    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn node_indices(&self) -> impl Iterator<Item = NodeIndex> {
        (0..self.len).map(NodeIndex::new)
    }

    pub(super) fn push(&mut self, id: NodeId, node: Node) -> NodeIndex {
        let ix = NodeIndex::new(self.len);
        assert_ne!(ix, NodeIndex::end(), "node index capacity exceeded");
        let pages = Arc::make_mut(&mut self.pages);
        if self.len % PAGE_SIZE == 0 {
            pages.push(Arc::new(Page {
                vertices: Vec::with_capacity(PAGE_SIZE),
                dirty: 0,
            }));
        }
        let page = Arc::make_mut(&mut pages[self.len / PAGE_SIZE]);
        if matches!(node.kind, NodeKind::DerivedMemory { dirty: true, .. }) {
            page.dirty |= 1 << (self.len % PAGE_SIZE);
        }
        page.vertices.push(Vertex {
            id,
            node: Arc::new(node),
            outgoing: Links::new(),
            incoming: Links::new(),
            superseded: false,
        });
        self.len += 1;
        ix
    }

    fn vertex(&self, ix: NodeIndex) -> &Vertex {
        &self.pages[ix.index() / PAGE_SIZE].vertices[ix.index() % PAGE_SIZE]
    }

    fn vertex_mut(&mut self, ix: NodeIndex) -> &mut Vertex {
        let pages = Arc::make_mut(&mut self.pages);
        &mut Arc::make_mut(&mut pages[ix.index() / PAGE_SIZE]).vertices[ix.index() % PAGE_SIZE]
    }

    pub(super) fn dirty_indices(&self) -> impl Iterator<Item = NodeIndex> + '_ {
        self.pages
            .iter()
            .enumerate()
            .flat_map(|(i, page)| mask_indices(i, page.dirty))
    }

    // Update the page mask and the persisted flag together.
    pub(super) fn set_dirty(&mut self, ix: NodeIndex, dirty: bool) {
        let pages = Arc::make_mut(&mut self.pages);
        let page = Arc::make_mut(&mut pages[ix.index() / PAGE_SIZE]);
        let offset = ix.index() % PAGE_SIZE;
        let NodeKind::DerivedMemory { dirty: flag, .. } =
            &mut Arc::make_mut(&mut page.vertices[offset].node).kind
        else {
            unreachable!("only derived nodes can be dirty")
        };
        *flag = dirty;
        if dirty {
            page.dirty |= 1 << offset;
        } else {
            page.dirty &= !(1 << offset);
        }
    }

    pub(super) fn id(&self, ix: NodeIndex) -> NodeId {
        self.vertex(ix).id
    }

    pub(super) fn superseded(&self, ix: NodeIndex) -> bool {
        self.vertex(ix).superseded
    }

    pub(super) fn outgoing(&self, ix: NodeIndex) -> &[(NodeIndex, EdgeKind)] {
        &self.vertex(ix).outgoing
    }

    pub(super) fn incoming(&self, ix: NodeIndex) -> &[(NodeIndex, EdgeKind)] {
        &self.vertex(ix).incoming
    }

    pub(super) fn add_edge(&mut self, from: NodeIndex, to: NodeIndex, kind: EdgeKind) {
        self.vertex_mut(from).outgoing.push((to, kind));
        let vertex = self.vertex_mut(to);
        vertex.incoming.push((from, kind));
        if kind == EdgeKind::Supersedes {
            vertex.superseded = true;
        }
    }

    pub(super) fn remove_manifest(&mut self, from: NodeIndex) {
        let deps: Vec<_> = self
            .outgoing(from)
            .iter()
            .filter_map(|&(to, kind)| (kind == EdgeKind::DependsOn).then_some(to))
            .collect();
        self.vertex_mut(from)
            .outgoing
            .retain(|link| link.1 != EdgeKind::DependsOn);
        for to in deps {
            self.vertex_mut(to)
                .incoming
                .retain(|link| *link != (from, EdgeKind::DependsOn));
        }
    }
}

impl Index<NodeIndex> for Pages {
    type Output = Node;
    fn index(&self, ix: NodeIndex) -> &Node {
        &self.vertex(ix).node
    }
}

impl IndexMut<NodeIndex> for Pages {
    fn index_mut(&mut self, ix: NodeIndex) -> &mut Node {
        Arc::make_mut(&mut self.vertex_mut(ix).node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EvidenceGraph;

    #[test]
    fn changing_an_edge_copies_only_its_endpoint_pages() {
        let mut graph = EvidenceGraph::new();
        let ids: Vec<_> = (0..3 * PAGE_SIZE)
            .map(|i| graph.insert_fact(i.to_string(), "d", 1, 1.0).unwrap())
            .collect();
        let mut branch = graph.clone();
        assert!(Arc::ptr_eq(&branch.graph.pages, &graph.graph.pages));
        branch
            .add_edge(ids[0], ids[2 * PAGE_SIZE], EdgeKind::Supersedes)
            .unwrap();
        for i in 0..3 {
            assert_eq!(
                Arc::ptr_eq(&branch.graph.pages[i], &graph.graph.pages[i]),
                i == 1
            );
        }
        assert!(std::ptr::eq(
            graph.get(ids[0]).unwrap(),
            branch.get(ids[0]).unwrap()
        ));
        assert_eq!(
            graph.latest(ids[2 * PAGE_SIZE]).unwrap(),
            [ids[2 * PAGE_SIZE]]
        );
        assert_eq!(branch.latest(ids[2 * PAGE_SIZE]).unwrap(), [ids[0]]);
    }
}
