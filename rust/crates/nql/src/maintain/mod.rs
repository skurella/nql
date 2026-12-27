//! Keeping a query's result current (`rust/STREAMING_ENGINE.md`).
//!
//! A [`View`] is made from a plan as built, before `push_down`, and its
//! catalog. Its [`sources`](View::sources) are what the plan reads. A step
//! takes the changes of the sources' values and gives the change of the
//! result; the first one inserts the values as they are at the start.
//!
//! Every node makes its own change from its inputs' changes, in id order. One
//! walk goes down the axes of the enclosing context `K` along the ids that
//! changed (`walk`), and the node's [rule](rules) is called once per touched
//! row of `K`. A node's value at any path, before and after the step, is
//! looked up through the plan (`lookup`): from what its rule keeps, or
//! computed from its inputs.

mod analysis;
mod bulk;
mod check;
#[cfg(feature = "std")]
mod closing;
mod errors;
mod explain;
#[cfg(feature = "std")]
mod finality;
mod lookup;
mod motion;
mod pending;
mod result;
mod rows;
mod rules;
mod save;
mod sources;
mod tables;
mod view;
mod walk;
mod why;

pub use analysis::Moves;
pub use check::approximately;
#[cfg(feature = "std")]
pub use closing::{Closing, Passed};
pub use explain::{Explained, Gives, Growth, Holds};
#[cfg(feature = "std")]
pub use finality::{Finality, Matched, Never, Sessions, Span as Window, Until};
pub use motion::{Inside, ListMotion, Motion};
pub use result::{Result as SavedResult, RESULT};
pub use rows::fields_id;
pub use save::{saved_error, Entry, Stored, FORMAT};
pub use sources::{SourceChange, SourceId, SourceInfo};
pub use view::{StepResult, View, ViewOptions};
pub use why::{id_text, Chosen, Used, UsedRow, Why};
