//! Nodes keep their positions. Each edge has one entry at each endpoint.

use std::ops::{Index, IndexMut};
use std::sync::Arc;

use arrayvec::ArrayVec;

use super::{EdgeKind, Node, NodeId, NodeIndex, NodeKind};

pub(super) const PAGE_SIZE: usize = u64::BITS as usize;
type Link = (NodeIndex, EdgeKind);

/// The manifest and the citations go away together.
fn is_source(kind: EdgeKind) -> bool {
    matches!(kind, EdgeKind::DependsOn | EdgeKind::Cites)
}

// The two directions share four slots. Keep outgoing edges first.
// Large adjacency lists grow independently and stay shared on a page copy.
#[derive(Clone, Debug)]
enum Links {
    Inline {
        edges: ArrayVec<Link, 4>,
        outgoing: u8,
    },
    Large(Arc<Overflow>),
}

#[derive(Clone, Debug)]
struct Overflow {
    outgoing: Vec<Link>,
    incoming: Vec<Link>,
}

impl Links {
    fn new() -> Self {
        Self::Inline {
            edges: ArrayVec::new(),
            outgoing: 0,
        }
    }

    fn slices(&self) -> (&[Link], &[Link]) {
        match self {
            Self::Inline { edges, outgoing } => edges.split_at(usize::from(*outgoing)),
            Self::Large(lists) => (&lists.outgoing, &lists.incoming),
        }
    }

    fn push(&mut self, link: Link, outgoing_edge: bool) {
        if let Self::Inline { edges, outgoing } = self {
            if !edges.is_full() {
                if outgoing_edge {
                    edges.insert(usize::from(*outgoing), link);
                    *outgoing += 1;
                } else {
                    edges.push(link);
                }
                return;
            }
            let (out, incoming) = self.slices();
            *self = Self::Large(Arc::new(Overflow {
                outgoing: out.to_vec(),
                incoming: incoming.to_vec(),
            }));
        }
        if let Self::Large(lists) = self {
            let lists = Arc::make_mut(lists);
            if outgoing_edge {
                lists.outgoing.push(link);
            } else {
                lists.incoming.push(link);
            }
        }
    }

    fn remove_dependency(&mut self, user: Option<NodeIndex>) {
        match self {
            Self::Inline { edges, outgoing } => {
                let split = usize::from(*outgoing);
                if let Some(user) = user {
                    if let Some(i) = edges[split..]
                        .iter()
                        .position(|&(from, kind)| from == user && is_source(kind))
                    {
                        edges.remove(split + i);
                    }
                } else {
                    for i in (0..split).rev() {
                        if is_source(edges[i].1) {
                            edges.remove(i);
                            *outgoing -= 1;
                        }
                    }
                }
            }
            Self::Large(lists) => {
                let lists = Arc::make_mut(lists);
                if let Some(user) = user {
                    lists
                        .incoming
                        .retain(|&(from, kind)| from != user || !is_source(kind));
                } else {
                    lists.outgoing.retain(|e| !is_source(e.1));
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Page {
    vertices: Vec<Vertex>,
    dirty: u64,
    superseded: u64,
}

#[derive(Clone, Debug)]
struct Vertex {
    id: NodeId,
    node: Arc<Node>,
    links: Links,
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

    pub(super) fn push(&mut self, id: NodeId, mut node: Node) -> NodeIndex {
        let ix = NodeIndex::new(self.len);
        assert_ne!(ix, NodeIndex::end(), "node index capacity exceeded");
        let pages = Arc::make_mut(&mut self.pages);
        if self.len.is_multiple_of(PAGE_SIZE) {
            pages.push(Arc::new(Page {
                vertices: Vec::with_capacity(PAGE_SIZE),
                dirty: 0,
                superseded: 0,
            }));
        }
        let page = Arc::make_mut(&mut pages[self.len / PAGE_SIZE]);
        if matches!(node.kind, NodeKind::DerivedMemory { dirty: true, .. }) {
            page.dirty |= 1 << (self.len % PAGE_SIZE);
        }
        node.text.shrink_to_fit();
        page.vertices.push(Vertex {
            id,
            node: Arc::new(node),
            links: Links::new(),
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
        self.pages[ix.index() / PAGE_SIZE].superseded & (1 << (ix.index() % PAGE_SIZE)) != 0
    }

    pub(super) fn outgoing(&self, ix: NodeIndex) -> &[(NodeIndex, EdgeKind)] {
        self.vertex(ix).links.slices().0
    }

    pub(super) fn incoming(&self, ix: NodeIndex) -> &[(NodeIndex, EdgeKind)] {
        self.vertex(ix).links.slices().1
    }

    pub(super) fn add_edge(&mut self, from: NodeIndex, to: NodeIndex, kind: EdgeKind) {
        self.vertex_mut(from).links.push((to, kind), true);
        let pages = Arc::make_mut(&mut self.pages);
        let page = Arc::make_mut(&mut pages[to.index() / PAGE_SIZE]);
        let offset = to.index() % PAGE_SIZE;
        page.vertices[offset].links.push((from, kind), false);
        if kind == EdgeKind::Supersedes {
            page.superseded |= 1 << offset;
        }
    }

    pub(super) fn remove_manifest(&mut self, from: NodeIndex) {
        let deps: Vec<_> = self
            .outgoing(from)
            .iter()
            .filter_map(|&(to, kind)| is_source(kind).then_some(to))
            .collect();
        self.vertex_mut(from).links.remove_dependency(None);
        for to in deps {
            self.vertex_mut(to).links.remove_dependency(Some(from));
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

    #[test]
    fn both_directions_survive_growth_removal_and_copy_on_write() {
        let mut links = Links::new();
        let edge = |n| (NodeIndex::new(n), EdgeKind::DependsOn);
        links.push(edge(1), false);
        links.push(edge(2), true);
        links.push((NodeIndex::new(3), EdgeKind::Supersedes), true);
        links.push(edge(4), false);
        assert_eq!(links.slices().1, [edge(1), edge(4)]);
        let mut short = links.clone();
        short.remove_dependency(None);
        short.remove_dependency(Some(NodeIndex::new(1)));
        assert_eq!(
            short.slices().0,
            [(NodeIndex::new(3), EdgeKind::Supersedes)]
        );
        assert_eq!(short.slices().1, [edge(4)]);
        links.push(edge(5), true);
        let mut fork = links.clone();
        assert!(matches!((&links,&fork), (Links::Large(a),Links::Large(b)) if Arc::ptr_eq(a,b)));
        fork.remove_dependency(None);
        fork.remove_dependency(Some(NodeIndex::new(4)));
        assert_eq!(fork.slices().1, [edge(1)]);
        assert_eq!(fork.slices().0, short.slices().0);
        assert_eq!(links.slices().1, [edge(1), edge(4)]);
        assert_eq!(links.slices().0.len(), 3);
    }

    #[test]
    fn superseded_mask_keeps_both_sides_of_page_boundaries() {
        let mut graph = EvidenceGraph::new();
        let ids: Vec<_> = (0..=2 * PAGE_SIZE)
            .map(|i| graph.insert_fact(format!("f{i}"), "d", 1, 1.0).unwrap())
            .collect();
        let base = graph.clone();
        for i in [0, PAGE_SIZE - 1, PAGE_SIZE, 2 * PAGE_SIZE - 1] {
            graph
                .add_edge(ids[2 * PAGE_SIZE], ids[i], EdgeKind::Supersedes)
                .unwrap();
        }
        for (i, id) in ids.into_iter().enumerate() {
            assert!(!base.is_superseded(id).unwrap());
            assert_eq!(
                graph.is_superseded(id).unwrap(),
                [0, PAGE_SIZE - 1, PAGE_SIZE, 2 * PAGE_SIZE - 1].contains(&i)
            );
        }
        let snap = graph.snapshot();
        assert_eq!(
            EvidenceGraph::restore_owned(snap.clone())
                .unwrap()
                .snapshot(),
            snap
        );
    }
}
