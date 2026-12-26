# Review: state, places and restarts

Of `streaming-spike` at 3d918d2. In progress: findings are added as they are confirmed. The tests are at the
end of the file, in `crates/nql/tests/review_restarts.rs` and as shell scripts.

## Critical

**1. Rows are lost for good when a run ends while commits are being gathered: Ctrl-C, a source that fails, a step that fails.**
`nql/src/session/follow.rs:617-655` (`Following::next`), `:693` (`hear`), `kept.rs:624` (`commit`), `nq/src/keep.rs:330-340`.
`hear` moves `log.position` on as each commit is taken, the changes wait in a local list, and
`next` returns early (`commit?`, or `is_cancelled` at the top of the loop) without making a step of them. `nq` then calls `finish`,
which saves `following.positions()`: positions past rows the view never got. The logs are told
`stored` too, so a Postgres slot forgets them. Only with `every:` (else nothing is behind when `finish` is called).
- `interrupt.sh`: Ctrl-C about 30 times while rows come, `every: 500ms`; three runs of five lost 135 to 150 rows from the middle.
- `a_source_that_fails_loses_what_the_other_gave`, `a_log_that_fails_loses_what_it_gave_before`: every time.
- `a_step_that_fails_is_not_saved`: where `View::step` itself fails, the half-made step is saved with the positions after it. The next start
  passes over the change that failed, in silence, with everything else of that step missing.

Fix: a position belongs to the step that took it. Keep each log's position in `hear` as `heard`, and move `position` to it only
once `view.step` returned `Ok`. A commit that is an error ends the gathering: make the step of what came before, and give the error at
the next call. After an error of `view.step` nothing is to be saved: `finish` must know (`broken`).
