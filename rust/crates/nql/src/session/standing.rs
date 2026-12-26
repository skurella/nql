//! What following a query takes, in the query's own words: the data behind
//! `explain --follow`.

use super::{session_error, Error, Prepared};
use crate::maintain::{Gives, Growth};
use crate::package::Names;
use crate::plan::node::{NodeId, NodeKind};
use crate::syntax::span::Span;

/// What following a query does.
#[derive(Clone, Debug)]
pub struct Standing {
    pub gives: Gives,
    /// What is kept between changes; empty: nothing.
    pub keeps: Vec<Keeps>,
    /// Where the query asks for work that a change makes again from the whole
    /// of a list.
    pub again: Vec<Span>,
    pub sources: Vec<Source>,
}

/// One thing kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keeps {
    pub grows: Grows,
    pub what: &'static str,
    /// The expression that causes it.
    pub span: Option<Span>,
}

/// How the memory of something kept grows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Grows {
    /// Not with what comes; to at most this many entries, where the query says.
    Bounded(Option<usize>),
    /// With the number of different values of the expression here.
    WithNumberOf(Option<Span>),
    WithInput,
}

/// What following does with one source.
#[derive(Clone, Debug)]
pub struct Source {
    pub name: String,
    /// How its changes name rows; None: it is read once.
    pub follows: Option<Names>,
    /// Rows only come, each after those there are.
    pub grows: bool,
    pub keeps_rows: bool,
}

impl Prepared {
    /// What `follow` does with this query.
    pub fn standing(&self) -> Result<Standing, Error> {
        if !self.can_change() {
            return Err(session_error(
                "nothing this query reads can change: there is nothing to follow",
            ));
        }
        let view = self.view(false)?;
        let explained = view.explain();
        let span = |node: NodeId| self.as_built_spans.get(node.index()).copied().flatten();
        let grows = |growth: &Growth| match growth {
            Growth::Bounded(most) => Grows::Bounded(*most),
            Growth::Values(node) => Grows::WithNumberOf(span(self.shown_key(*node))),
            Growth::Input => Grows::WithInput,
        };

        let mut keeps: Vec<Keeps> = Vec::new();
        for held in &explained.keeps {
            let one = Keeps {
                grows: grows(&held.growth),
                what: held.what,
                span: span(held.node),
            };
            if !keeps.contains(&one) {
                keeps.push(one);
            }
        }
        let feeds: Vec<_> = view.sources().map(|source| source.feed.cloned()).collect();
        let sources = explained.sources.into_iter().zip(feeds);
        let sources = sources.map(|((name, changes, keeps_rows), feed)| Source {
            name,
            grows: feed.as_ref().is_some_and(|feed| feed.grows),
            follows: feed.filter(|_| changes).map(|feed| feed.names),
            keeps_rows,
        });
        Ok(Standing {
            gives: explained.gives,
            keeps,
            again: explained.again.into_iter().filter_map(span).collect(),
            sources: sources.collect(),
        })
    }

    /// The node to name a key by: of a key of one field, that field's value.
    fn shown_key(&self, node: NodeId) -> NodeId {
        match self.as_built.0.kind(node) {
            NodeKind::Struct { fields } if fields.len() == 1 => fields[0].1,
            _ => node,
        }
    }
}
