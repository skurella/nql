//! The `type:` and `plan:` sections, or `annotation error:` / `unsupported:`.

use super::{Describing, Step};

pub(super) fn run(_describing: &mut Describing) -> Step {
    Step::NotBuilt
}
