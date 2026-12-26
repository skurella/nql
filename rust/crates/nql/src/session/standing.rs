//! What following a query takes, in the query's own words: the data behind
//! `explain --follow`.

use super::{session_error, Error, Prepared};
use crate::error::{ErrorKind, NqlError};
use crate::maintain::{Finality, Gives, Growth};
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
    pub final_rows: FinalRows,
    /// Whether a source of it says when its rows happened.
    pub timed: bool,
}

/// When the rows of a followed query's result are final.
#[derive(Clone, Debug)]
pub enum FinalRows {
    /// As they come.
    Arrival,
    /// As the watermarks pass what they wait for.
    Waits(Waits),
    /// No row ever is.
    Never { why: String, span: Option<Span> },
}

/// What a row waits for, and what is kept until then.
#[derive(Clone, Debug)]
pub struct Waits {
    /// The source whose rows, or groups of them, are the result's, and its
    /// event time.
    pub source: String,
    pub time: String,
    /// Where the rows are groups: the key that names the window.
    pub window: Option<Option<Span>>,
    /// How long after that, in nanoseconds, a matched row can still come.
    pub ahead: i128,
    /// Where the rows are sessions: the pause that ends one.
    pub session: Option<i128>,
    pub matched: Vec<WaitsFor>,
}

/// A source whose rows the result's rows look at.
#[derive(Clone, Debug)]
pub struct WaitsFor {
    pub source: String,
    pub time: String,
    /// A row of the result's source at `t` looks at rows from `t - behind`;
    /// None: nothing bounds them from below, and they are kept for ever.
    pub behind: Option<i128>,
    /// And before `t + ahead`.
    pub ahead: i128,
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
        let timed = view.sources().any(|s| s.reader.event_time().is_some());
        let sources = explained.sources.into_iter().zip(feeds);
        let sources = sources.map(|((name, changes, keeps_rows), feed)| Source {
            name,
            grows: feed.as_ref().is_some_and(|feed| feed.grows),
            follows: feed.filter(|_| changes).map(|feed| feed.names),
            keeps_rows,
        });
        Ok(Standing {
            final_rows: self.final_rows()?,
            timed,
            gives: explained.gives,
            keeps,
            again: explained.again.into_iter().filter_map(span).collect(),
            sources: sources.collect(),
        })
    }

    /// When each row of the result is final.
    pub fn final_rows(&self) -> Result<FinalRows, Error> {
        let view = self.view(false)?;
        let span = |node: NodeId| self.as_built_spans.get(node.index()).copied().flatten();
        Ok(match view.finality() {
            Finality::Arrival => FinalRows::Arrival,
            Finality::Never(never) => FinalRows::Never {
                why: never.why,
                span: span(never.node),
            },
            Finality::Watermark(until) => {
                let matched = until.matched.iter().map(|matched| WaitsFor {
                    source: view.source_name(matched.source).to_string(),
                    time: matched.field.clone(),
                    behind: matched.behind,
                    ahead: matched.ahead,
                });
                FinalRows::Waits(Waits {
                    window: view.window_node(&until).map(span),
                    ahead: until.matched.iter().map(|m| m.ahead).max().unwrap_or(0),
                    matched: matched.collect(),
                    source: view.source_name(until.anchor).to_string(),
                    session: until.sessions.map(|sessions| sessions.gap),
                    time: until.field,
                })
            }
        })
    }

    /// Refuses a query no row of whose result would ever be final, with the
    /// expression to blame.
    pub fn check_final(&self) -> Result<(), Error> {
        match self.final_rows()? {
            FinalRows::Never { why, span } => Err(self.never_final(why, span)),
            _ => Ok(()),
        }
    }

    pub(super) fn never_final(&self, why: String, span: Option<Span>) -> Error {
        let why = format!("no row of this result is ever final: {why}");
        match span {
            Some(span) => {
                let error = NqlError::new(ErrorKind::Annotation, why, span);
                Error::of_query(error, &self.query)
            }
            None => session_error(why),
        }
    }

    /// The node to name a key by: of a key of one field, that field's value.
    fn shown_key(&self, node: NodeId) -> NodeId {
        match self.as_built.0.kind(node) {
            NodeKind::Struct { fields } if fields.len() == 1 => fields[0].1,
            _ => node,
        }
    }
}
