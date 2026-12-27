# AGENTS.md

Guidance for coding agents (Claude Code, Codex) working in this repository.

## Repo layout

- `docs/` — an [mdbase](https://mdbase.dev) collection; `docs/README.md` is its map. Each page's frontmatter gives its `type` (defined in `docs/_types/`), a `title` and a one-line `summary`.
- `docs/language/` — language specification (type `language`; aspirational, ahead of impl, where a page's `status` is `partial` or `planned`). Type rules, including optional values (`T?`), are in `primitives.md`, `operators.md` and `optional-values.md`.
- `docs/implementation/` — implementation specs (type `implementation`); `invariants.md` lists the invariants.
  - `scope.md` and `name-lowering.md` — **authoritative spec** for the scope / name-resolution model, which the LQP builder implements; what a name, `it`, a binder and a step mean in the language is in `docs/language/` (`names.md`, `it-and-binders.md`, `steps.md`, `enclosing-context.md`). Read these before touching `lqp/builder.py` or `scope.py`.
  - `lqp.md` — **authoritative spec** for the LQP shape (single-tier DAG with access nodes for destructuring); what each node holds is in its docstring. Read this before touching the `nql/planner/lqp/` package or `executor.py`.
  - `cardinality.md`, `alignments.md` and `lifts.md` — **authoritative spec** for alignment, cardinality and lifts.
- `docs/directions/` — direction docs (type `direction`): dated designs that guide upcoming work.
- `python/` — the authoritative implementation. Python commands run from there.
- `rust/` — the Rust port, built on the `rust-port` branch: a Cargo workspace of `nql`, `nql-conformance` and `nql-wasm`. Rust commands run from there; the plan is `docs/directions/2026-12-09-rust-port.md`, the module layout and dependency rule are in `rust/crates/nql/src/lib.rs`.
- `web/` — the site and playground; see `web/AGENTS.md`.

## Collaboration discipline

- When the user asks to suggest, propose, discuss, think harder, or otherwise requests a decision point before implementation, stop after presenting the recommendation. Do not modify files, regenerate snapshots, or run implementation steps until the user explicitly approves that plan.
- When proposing a restructuring of files, show each option as a concrete file tree plus one example file, before implementing: the test restructure took four layouts because options were described rather than shown.
- When asked to reduce duplication or reshape existing code, first identify the existing local pattern and preserve the useful signal it exposes, especially test names, snapshot names, and query/input visibility.
- When implementing forces a choice the docs don't make, list it as a question for the owner rather than deciding silently.
- Ask the owner one question at a time or in small batches, in plain chat, never through interactive prompts: no AskUserQuestion, and no `ask` or `actions` in WrapUp (the next-step box with answer buttons), whose recap alone is fine. A question goes in the message text only. Preserve the owner's attention. The owner: "Please stop asking me interactive questions - I thought the rules were explicit about that."
- Present things in an easily consumable way, as if chairing a meeting with a running agenda: the owner is not prepared, sees only your last reply and remembers only a few key concepts. Open each reply with a TL;DR of a few bullet points, and never send a wall of text. When several decisions are needed, pick the one to settle first (one the others depend on), name each of the others in one teaser bullet ("We'll need to settle: …. First: …"), and present only the first, in full. Once it is settled, say where you recorded it, list what remains (skip the list after a short discussion), and start the next. The owner: "It is YOUR responsibility to present things to me in an easily consumable way… I cannot possibly read that much stuff."
- When options were given more than one turn ago, or when re-asking, restate each option in full. Don't refer to earlier numbering.
- Use the repo's terms, as defined in `docs/implementation/` (`cardinality.md`, `alignments.md`, `lifts.md`, `scope.md`, `lqp.md`) and `docs/language/` (`enclosing-context.md`, `optional-values.md`, `error-propagation.md`): alignment, cardinality, lift / `LiftNode`, pointwise, broadcast, enclosing context `K`, input frame, projection (`x.(e)`), struct projection (`x.{…}`), mint a fresh alignment, axis (one position in a cardinality), optional (not "nullable"), error propagation (not "runs"), and so on. Don't make up synonyms ("label" or "axis" for alignment, "fit" for lift). For example, a nested projection is evaluated once per enclosing row, its input lifted to that row. If a new term is truly needed, define it once, where it is first used, in terms of the existing ones. The `{…}` of a struct literal, a struct projection or a function argument is a *struct* and its entries are *fields*, in code and docs alike; don't call them a body or items.
- When a discussion with the owner has not made good progress for a few turns, or the owner says the responses confuse them, have a Sonnet subagent check the terminology of the next explanation or plan before sending it: every term either exists in the repo or is defined earlier, ideally in the same message, and is actually needed.
- When the owner must choose between alternatives, explain the one point being expanded fully and in plain language: one sample data set throughout, pseudocode for each alternative, and a table of example queries with each alternative's result. Never use a label you coined yourself. Write example inputs and outputs as complete literal NQL values from the real catalog: no invented shorthand, aliases or placeholders, even to shorten a message. Show the data being queried before the results. In a comparison table, never write "same": write the value, or "same as <column>".
- When the owner asks for more detail on a proposal, rewrite it as design documentation of just the proposal: describe each component thoroughly (its purpose, what it holds, what it gives, who creates it and who reads it) before the examples, rather than appending examples and discussion to one-line descriptions. The owner: "take ownership of presenting the information in an approachable way."
- When presenting decisions, mark which are language semantics and which are implementation choices, and keep the latter out of the spec: which error is raised when several reach the result is the implementation's choice.
- Say whether each part of a message is a recommendation, a decision for the owner, or context. Ask only about what is being discussed now: don't end each reply with a summary of every pending decision, and don't re-ask a deferred decision in every message. Remember the rest yourself and bring it back at key events (a prototype built, the other decisions made, a PR merged) so it isn't lost, and don't assume an answer unless told to. Help the owner stay focused.
- Number items consistently across replies: if a numbered list was started since the owner's last message, continue its numbering or use a different scheme, never a second list from 1.
- When showing the owner a review of docs, go file by file, precise rather than long.
- When reconciling a design doc with `main`, distinguish a divergence from a gap. For a divergence, show the same query, its verified result on `main`, and the result the doc calls for. A gap is a feature that has yet to land. Keep its direction unless there is a concrete problem. Identify any proposal of your own and explain why it is needed.
- When the owner reviews in batches, apply the confirmed batch, briefly report the result, and bring the next unresolved item into the same reply. Track settled decisions. When only optional cleanup remains, say the substantive review is complete.
- Keep an evolution doc focused on the decisions that guide upcoming work. Trim historical status and explanations of settled behavior when they stop informing those decisions. Keep an upcoming design visible when the owner expects to act on it, even if the language reference also describes it.
- When arguing a language design choice, compare how languages in common use decide it, with the trade-offs each made. Never weigh the cost of editing this repo's files.
- Before implementing a language convenience, show the owner the queries it enables next to the equivalent queries that already work, and get a go-ahead on the feature itself.
- Check claims about what `main` does by running queries, not from summaries or memory.
- A design doc fixes the language's mechanics; what each function does belongs in that function's page under `docs/language/`.
- When a step needs the owner's own machine or accounts (a Cloudflare dashboard, a local login), queue a local session for it right away, with a standalone prompt, rather than listing manual options. If the owner says it did not start, queue it again rather than switching approach.
- Long design discussions degrade. Once a design converges, hand off to a fresh session.
- After a design changes, re-check each earlier point against the new design before restating it.
- Before the spec of a sizable language feature merges, a spike implements it and checks every example in the spec.
- Focus on the language, not execution corner cases. Don't raise numeric edge cases such as huge-number overflow with the owner; it is too early for them.
- Nothing flattens a nested list except `flatten`: aggregates, list functions such as `group` and `sort`, and `.` act on the immediate elements of their input. Ask the owner when a case is ambiguous.
- **The core language must be consistent and concise, with as few corner cases as possible.** This guides every language decision. It is a POC: breaking compatibility is fine, and existing queries never justify a corner case. Decide each departure from existing behaviour by common sense, and state what is gained and what is lost. Prefer clean direct changes over compatibility shims or transitional adapters unless the user explicitly asks for a migration path.

## Pull requests

These apply to every agent that prepares a PR:

- **Fable subagents review, and only review.** A fresh Fable subagent
  (Opus when Fable is unavailable) reviews plans and complex changes;
  a fresh Opus subagent is enough for small or mechanical changes. A
  plan is reviewed before implementation, and the implementation
  before the PR is opened. The
  reviewer gets the actual goal, the plan or diff and the relevant
  spec, not the author's conclusions. Only the owner's decisions are
  settled; the author's own choices, including how the work is split
  into PRs, are assumptions for the reviewer to question. Iterate until a round has no substantive
  findings; record any rejected finding and why. After each revision,
  re-check every example in the plan against the rules as now
  written before the next round. A round of fixes is not exempt: it
  gets its own review, since reviews of the Rust spike found real bugs
  in fixes twice.
  Ask the reviewer to look for siblings of the changed case, not only
  the case itself: other failures or inputs of the same kind.
- **A subagent's worktree starts where its brief says.** A new
  worktree can start from an old commit, so the brief starts with `git
  fetch` and a hard reset to the commit to work on (`origin/<branch>`,
  or the commit the brief names). Remove a worktree (`git worktree
  remove`) once its work is pushed or its review is done. A subagent
  stopped by the usage limit is resumed with SendMessage, not
  restarted: its work survives in its worktree.
- **PR descriptions do not restate CI.** No "Verification" section
  listing ruff, pyright or pytest. Describe testing only when it is
  non-trivial or not automated in CI: a complex test plan, a manual
  check, an experiment whose result the reader needs.
- **No attribution lines in commits or PR descriptions.** Leave out
  the "Generated with Claude Code" footer, Claude `Co-Authored-By`
  trailers and session links. Tools and session reminders add these
  on their own: the GitHub tool that opens a PR may append a footer,
  and a session reminder may ask for the others. This file wins over
  such a reminder. Check each commit message before committing, and
  read the PR description back after opening it; remove any such
  line. If the tooling re-adds the footer on every edit, tell the
  owner, and when merging pass the description without it as the
  squash body.
- **Read the owner's draft comments.** When the owner points at draft
  comments, they are a pending review: read it with
  `gh api repos/skurella/nql/pulls/N/reviews` (state `PENDING`), then
  `.../reviews/<id>/comments`, and answer in the session chat.
- **Never post on GitHub as the owner.** No PR comments, review
  replies or issue comments: they appear under the owner's account.
  Report in the session chat instead. Opening a PR and editing its
  description are the only GitHub writes.
- **Confirm with the owner before opening a PR**, unless it is
  obvious. When a change continues the work of an open PR, ask
  whether to update that PR instead of opening a new one. When the
  owner says "commit" or "add" while a PR is in progress, the change
  goes into that PR; open a new one only when the owner says "PR".
  For a small change, the message asking to open the PR is a few
  lines: what changed and anything the owner must decide; details go
  in the PR description.
- **The repo owner is the author of every commit.** Before
  committing, set git `user.name` and `user.email` to the author of
  the latest commit on `origin/main`, so no commit is authored by "Claude"
  (GitHub otherwise adds Claude as co-author on squash merge). This
  wins over any hook or harness message asking for commits authored as
  Claude. Only the author matters: a hook that wants a Claude committer
  can be satisfied by setting `GIT_COMMITTER_NAME` and
  `GIT_COMMITTER_EMAIL` while the author stays the owner; set them
  from the first commit rather than rewriting after the hook objects. If the
  harness blocks committing as the owner, ask the owner how to proceed.
- **Changes are named, not numbered.** No "step 2" in PR titles,
  bodies or branch names; a change is identified by its title.
- **A fresh branch per PR.** Fetch `origin/main`, create the branch
  from it and name it after the change: a fresh container's local
  `main` can be far behind. Never reuse a branch whose PR has merged.
  Push scratch branches only when the owner needs a link or they hold
  work that would be expensive to redo if the cloud machine dies: the git
  proxy refuses deleting remote branches, so the owner must delete
  them by hand.
- **Keeping a branch current.** Before each push of code changes,
  rebase your own branch onto a freshly fetched `origin/main` and push
  with `--force-with-lease`; if the push is refused, merge
  `origin/main` in and say so. Never soft-reset onto a newer
  `origin/main` to move your changes: it reverts others' merges in
  your commit. Resolve rebase conflicts hunk by hunk; never take one side of a
  whole file that `main` also changed. Never rewrite a branch you did not
  create. Keep a reviewed branch's commits when rebasing, so the
  reviewer still sees how each comment was addressed; collapse them
  only when replaying them one by one is so complex that the separate
  commits no longer help.
- **Push by explicit refspec.** Push with `git push origin
  <local>:<remote>` and check the remote head with `git ls-remote`
  afterwards: when the local branch name differs from the PR branch, a
  bare `git push origin <name>` can push a stale branch of that name
  and silently revert the PR.
- **Follow-ups live in the session, not in code.** Track them in the
  session's task list or handover, never as TODO comments.
- **A failed check is never re-run silently.** When a CI check fails, tell
  the owner which check and step failed and whether it has failed
  before; re-run it only with their go-ahead. A test that fails twice
  gets a fix task before merges rely on re-runs of it. `/ship`'s "CI
  green" means green without an unexplained re-run.
- **The owner merges.** Do not merge a PR unless the owner says so in
  your session. In orchestrated work, the session the owner approves
  a PR in merges it, whether the child or the orchestrator; no
  session acts on approval relayed from another.
- **A PR's description is its merge commit message.** A squash
  merge uses the PR title with ` (#N)` appended as the commit title
  and the PR description verbatim as the body. Do not write a shorter
  or different message by hand. Re-read the description against the
  final diff just before merging: a stale sentence otherwise becomes
  history.
- **Refactors go first, in their own PR.** A behaviour change does
  not carry the restructuring that prepares for it. A refactor that
  rewrites executor code compares old against new on generated
  inputs, including empty lists and every depth combination. A
  refactor that claims no output change compares the playground's
  outputs (plan text, plan graph, hover types, results, errors) on
  `origin/main` and the branch for every query in `python/tests` and
  the web example files: in #99 this caught a span bug a plan review
  had ruled out.
- **A semantic change reports a before/after comparison.** When a PR
  changes what existing queries mean, run every query in
  `python/tests/queries.py` on `origin/main` and on the branch, and account
  for each difference in the PR description. Also run generated
  queries that vary the changed construct's inputs and contexts, and
  report how many differ and whether any moved between success and
  error. A change to what the LQP builder accepts or rejects is always
  checked against a large set of generated queries, not only
  hand-picked probes. `python/tools/querydiff.py compare origin/main`
  runs both and reports each difference. A prototype of a semantic
  change updates snapshots in place and leaves tests in their lists,
  so its diff shows each changed result; move tests only once the
  owner adopts it.
- **Changes to the plan are displayed with care.** A change that
  affects the query plan makes sure the plan still displays correctly
  and readably: the LQP text, `nql/tooling/plan_graph.py` and the
  playground. Ask the owner to confirm any change to how the plan is
  displayed.
- **One name for one fact.** A fact keeps the same name in every
  layer it appears in: the node, the text plan, the tooling export.
  Before pushing, check each new identifier against the name the code
  already uses for the same fact (the executor's `depth`,
  `Context.input`, the `_lqp` suffix for nodes), and ask reviewers
  to check names too.
- **Keep named intermediates.** Don't inline a well-named
  intermediate variable to save a line; but a local that only renames
  an attribute adds nothing, so inline it.
- **Review the diff, not only the result.** Before pushing, read the
  PR's diff against `origin/main`, not only the code it leaves: after
  rework, a change can end up equivalent to what it replaced, and it
  then comes out of the diff. Changes that improve the code stay.
- **Code style the owner asks for in review.** Prefer `match` on a
  declaration's kind over identity or `isinstance` chains. Assert what
  a value is, not what it isn't. Keep facts recorded about the same
  node in one record rather than parallel side tables, and name a dict
  from nodes to facts for the fact (`spans`), not for its keys
  (`nodes`). Error messages state the fact (`no field 'x'`); don't
  add hints that guess the user's intent unless the owner asks, and
  don't complicate the code to make a message more precise yet. Put
  code in a named module, not in a package's `__init__.py`. No
  compound boolean expressions in asserts or conditions: split them
  with an `if` (where ruff forbids the nested `if`, name the
  condition), but don't name simple arithmetic like
  `len(a) - len(b) == 1`. Build types and nodes with explicit
  constructors, not `dataclasses.replace`. A field that records a
  fact, such as a type's flags, has no default, so every construction
  states it. Give each block of a long function a one-line comment
  saying what it does, and separate it from the next block by a blank
  line. Use an assignment expression for
  check-and-return (`if (error := f(x)) is not None: return error`).
  Don't join two different behaviours in one condition
  (`if x is None or isinstance(x, E): return x`); use `match` or
  separate `if`s. Wrap a computation that may raise in one helper that
  returns a value (`attempt(lambda: ...)`) rather than repeating `try`
  blocks.
- **Keep built nodes alive.** The LQP builder keys what it built by
  `id(node)`, so code that makes AST or LQP nodes outside the parser
  keeps them referenced for the builder's lifetime: a freed node's
  reused id trips "AST node built twice".
- **Examples in a README are executed by a test**, so their outputs
  cannot drift.
- **Test data varies in size.** Tests of a per-element change use
  elements of different sizes, an empty one included: when every
  course had three lectures, `(courses.lectures).(count(it))` gave
  `[3, 3, 3]` whether `it` was bound right or wrong.
- **Tests mirror the source tree.** Unit tests for
  `nql/<path>/<module>.py` go in `tests/<path>/test_<module>.py`: test
  directories carry the source directories' names, and a `test_` name
  stands for a source file. When one module's tests span several
  files, they go in a `tests/<path>/test_<module>/` package, as
  `test_executor/` does. Each test directory has an `__init__.py`. The
  exception is the query corpus: its queries are the families in
  `tests/queries.py`, on the catalogs in `tests/catalogs.py`, and each
  family's snapshot test is `tests/planner/snapshot/test_<family>.py`.
- **Tests use the repo's existing tools.** Test data is Python values
  and syrupy snapshots, not a new file format or library: the owner
  rejected a hand-written text format ("no custom formats").
- **A fact lives in the object it describes.** A fact a test needs,
  such as the catalog a family of queries runs on, is an argument of
  the object that holds the queries, not a naming convention (a list
  name's suffix), a string to look up, or a scan of module globals.
  When removing such a pattern, grep for every instance of it.
- **Snapshots record what happens; they don't pin outcomes.** Don't
  declare that a query must fail or succeed: a snapshot shows its
  result or error, so an error that becomes a result when a feature
  lands shows up in review.
- **Generated files stay readable on GitHub.** Split a snapshot file
  by topic so each stays a few thousand lines: GitHub does not render a
  33k-line file.
- **Reuse one parser in test helpers and tools.** Building a `Parser`
  per query recompiles the grammar: it made the suite five times
  slower, and was 96% of querydiff's run time.
- **Tooling exports raw facts.** `nql/tooling/` exports LQP facts as
  they are; presentation (labels, wording) is derived in `web/`.
- **A new language capability reaches the site.** A PR that changes
  what the language can do updates the language tour
  (`web/lib/tourExamples.json`), the Language page's planned features
  and the landing roadmap in the same PR, following `web/AGENTS.md`:
  it says how their queries are checked, and that any change a
  visitor sees comes with before and after screenshots.
- **A dependency bump lists the behaviour it turns on.** When an
  update turns on new runtime behaviour, such as a newer wrangler
  `compatibility_date`, the PR description lists what it turns on, so
  the owner decides knowingly; it is not just silencing a warning.
- **Doc edits stay minimal.** Change only statements the PR makes
  false or newly true. Do not restate one fact across `docs/`,
  `AGENTS.md` and docstrings, and rewrite an outdated example rather
  than adding a "this works today" caveat beside it. A fact has one
  home page in `docs/` (see `docs/README.md`). Code and tests never
  refer to a page in `docs/directions/`. Before editing a direction
  page, ask the owner whether to.

## The Rust port

Rust is built on the long-lived branch `rust-port`, which reaches
`main` through one merge pull request, at the switch. These rules live
on `rust-port` only: until the switch, nothing about the port goes to
`main`, not even its rules.

- **Only Rust-port work and catch-ups merge into `rust-port`.**
  Python, docs and web changes that are not about the port land on
  `main` first and reach `rust-port` through a catch-up; those that are
  (such as the corpus export) land on `rust-port`.
- **Sessions doing port work follow this branch's rules.** A session
  whose checkout is `main` reads `AGENTS.md` and `.claude/commands/`
  on `origin/rust-port` before it briefs, reviews or merges port work
  or adds a rule for it,
  and every brief for port work says so: `main`'s `/ship` would squash
  a catch-up.
- **Port rules have their own rules PR, into `rust-port`.** It is the
  one open rules PR for this branch, shared like the one for `main`,
  but it merges `origin/rust-port` in rather than `origin/main`. The
  rules PR for `main` never carries port rules.
- **For a PR into `rust-port`, read `origin/rust-port` wherever this
  file names `origin/main` as a PR's base or as what to compare
  against:** for example the fresh branch, keeping it current,
  reviewing the diff, stacked PRs, before/after comparisons and the
  orchestrator's check that a merge landed. Such a PR is squash-merged, like one into
  `main`. A catch-up is the exception, below.
- **A catch-up brings `main` in with a merge commit.** On a branch
  made from `origin/rust-port`, it merges `main` up to the commit of
  one PR, or of a few small ones, past what `rust-port` holds. In
  later commits on the same branch it ports to Rust what they change
  in a part Rust already implements (syntax, types, plans, results,
  tooling, the playground), and updates the plan's direction page
  where they make it false. Its review reads each merge commit's
  conflict resolutions (`git show --remerge-diff`) and the port (`git
  log -p --first-parent --no-merges` after the merge of `main`), not
  the diff against `origin/rust-port`, which shows all of `main`'s
  changes. It is never rebased: when `rust-port` moves under
  it, it merges `origin/rust-port` in. It is merged with "Create a
  merge commit", the PR title plus ` (#N)` as the commit title and the description
  verbatim as the body, and never squashed or rebase-merged. A session
  that finds that merge method unavailable stops and tells the owner.
- **Python and Rust are compared on raw values with exact equality**
  (type, bits, key order): rendering through JSON hid differences in
  NaN, large integers, `-0` and key order. A classifier that files
  differences under the departures from Python that the plan records
  matches on both sides' outcomes (result or error), not on the query
  text: one that read the text filed 57% of a planted bug's
  differences as departures.
- **Cargo runs two jobs at a time.** Run it with `CARGO_BUILD_JOBS=2`
  and set that in every brief: parallel builds on a 4-core, 15 GB
  container got processes killed for lack of memory.

## Orchestrated multi-PR work

When an effort is split into several PRs coordinated by an
orchestrator session:

- **What the orchestrator does.** It proposes how to factor the work:
  how to split it into sessions and PRs, in what order, and which
  session takes a follow-up. It spots similarities between pieces of
  work and tells sessions about each other's work that affects them.
  The owner decides what goes where and how it is split. It keeps track
  of open and punted work and reports it when asked. It presents
  spike reports and answers the owner's questions. It does not ask the
  owner questions that belong to a child (the child asks them in its
  own session), and does not report merges or relay routine child
  updates: the owner knows or will ask.
- **Find existing work before assigning it.** Before starting a
  session or giving it a feature, search every open PR (title, body,
  diff), every unmerged branch's commit messages, and every active
  session's title and summary for the feature, by its spec section
  and by its syntax (`xs[0]`, `index`), not by remembered titles:
  #83 "Row access" already implemented integer indexing when a new
  session was started for it. Track work by feature, mapping each
  spec section to the PR, branch or session that holds it, built from
  their contents.
- **Check state, don't trust reports.** Before acting on or repeating
  a claim about a PR or branch (open, merged, still needed), check it
  on GitHub or `origin/main`; a handover can be out of date by the
  time it is read.
- **One child session per PR, running Opus.** The orchestrator's
  first message to the child gives the change, the relevant spec or
  design text, anything already established, and permission to rebase
  its own branch and push with `--force-with-lease` (without it the
  session refuses the force push). Session titles are lowercase
  (`integer indexing`); the child implements, verifies,
  pushes and opens the PR.
- **Separate sessions, separate branches.** A session never pushes
  to a branch another session has used, unless they agreed to share
  it, as orchestrators share the rules PR (below). Within a session, work on
  each concurrent PR, and give each running reviewer its checkout, in
  its own git worktree, so switching branches never changes files
  under a reviewer.
- **Children talk to the orchestrator, not to each other.** A child
  needs to know only its own task and what reaches it through the
  orchestrator.
- **Children ask the owner directly.** A child puts its plans,
  questions and decisions to the owner in its own session chat, not
  through the orchestrator. It sends the orchestrator only what this
  file or a directory's `AGENTS.md` routes through it, and at most a
  one-line note of a plan for awareness. The orchestrator raises a
  child's work with the owner only when the orchestrator itself
  should act, such as proposing shared groundwork. A spike is the
  exception: it reports to the orchestrator, which presents the
  report to the owner.
- **Merges are announced, and relayed selectively.** Each child tells
  the orchestrator as soon as its PR is merged, and only after the
  merge call has succeeded. The orchestrator
  checks that the merge is on `origin/main` before relaying it (a
  merge call can fail after the child reports it), then decides which
  children with open PRs the merge affects (their code
  overlaps, or their approach depends on what changed) and tells only
  those what landed and what it means for them. Changes to a PR that
  is still open are not relayed; they are noise until they land.
- **Same change, same session.** Give a follow-up that applies the
  same rule to the same code to the session already doing it, as its
  next PR, rather than to a new session: a new one re-reads, re-plans
  and rebases against the first, and is one more for the owner to track.
- **The orchestrator spots shared groundwork.** When several children
  need the same preparatory change, the orchestrator proposes to the
  owner and to those children that it lands first, as its own PR, and
  says which child does it.
- **Rule changes go through the orchestrator.** If the owner gives a
  child a rule meant for an `AGENTS.md` file, the child does not edit
  any `AGENTS.md`. It sends the rule to the orchestrator in the
  owner's words. The orchestrator adds it to the open rules PR of the
  branch it applies to. Only
  rules go through the orchestrator: a PR that makes a fact in a rules
  file false (a path, a module name, the architecture) fixes that file
  itself.
- **Orchestrators share one rules PR.** There may be several
  orchestrators (language, web, …), but at most one open PR per
  long-lived branch (`main`, and `rust-port`: see "The Rust port")
  changes the rules in the rules files (`AGENTS.md`, `web/AGENTS.md`,
  `.claude/commands/`, `.agents/skills/`). Before opening one, look for an open rules PR from
  any orchestrator and push to it instead; only orchestrators push to
  it. Fetch it before each change, add commits on top, and push
  without force, merging its base branch in rather than rebasing, so
  no orchestrator overwrites another's commits.
- **A finishing child hands over.** When a child's work is done, it
  sends the orchestrator, in one message: everything it found but did
  not do, each item with enough context to brief a new session; and
  what it learned that should change these rules (what went wrong or
  cost time, and the rule that would have prevented it); and whether
  it is still handling other work, such as another PR or an open
  discussion. The orchestrator then archives the session if it is not.
  Before briefing a new session with an item from a handover, the
  orchestrator checks on the latest `origin/main` that the item is
  still needed and what it would change for someone using the site or
  the language.
- **Features wait for the refactor that reshapes them.** When a
  sibling's open refactor replaces the structure a feature extends,
  start the feature after that refactor merges: rebasing across it
  costs a re-adaptation and another review round. A PR that needs
  fundamental rework, or waits on a major refactor with no clear
  direction yet, is a draft; mark it ready when reviewing its code
  makes sense. Once a PR has been re-adapted across two refactors,
  run its example queries on the latest `main` and ask the owner
  whether it is still wanted before porting it again.
- **Moves land first.** A PR that moves or renames a module merges
  before other PRs that edit the moved files, which rebase after it.
  Other work does not stall for a move.
- **Stacked PRs are fine; GitHub's Stacks feature is not.** A
  session may open a PR based on another PR's branch, under the usual
  rules for opening a PR. Don't turn on GitHub's Stacks feature for
  them: it stops agents from merging the PRs.
  After the lower PR is squash-merged, move the upper branch with
  `git rebase --onto origin/main <old-lower-branch>`; a plain rebase
  replays the already-merged commit.

## Spikes

A spike answers a question with a measured result; its code is not
merged. It runs without waiting for the owner:

- **Decide and record.** Make every decision yourself and keep going.
  Record each one as it is made: what was undecided, the options, the
  choice and why, and which results depend on it.
- **Present decisions for confirmation.** The report lists the
  decisions, numbered, under their own heading, separate from open
  questions. The owner confirms reading each one individually; nothing
  acts on a decision before that.
- **Display is out of scope.** A spike need not keep the plan's
  display (LQP text, plan graph, playground) working.
- **Test claims differentially.** A spike that transforms plans runs
  every corpus query and generated queries, on several reshaped
  catalogs, with a timeout, and says which it ran: the corpus alone
  missed almost every bug the optimizer spike found. Each bug found in
  existing code goes to the orchestrator, so it reaches the test
  corpus.
- **Review per area until clean.** Give each reviewer one area and
  keep running rounds until one finds nothing substantive; reviews
  kept finding real bugs through round five.
- **Long runs survive idling.** A long run writes incremental,
  resumable output, and the session schedules a `send_later` before
  waiting on it: a background run dies when the session goes idle.

## NQL is not SQL (load-bearing)

NQL's data model **nests**: a struct field can be a table, a query
can convert table↔struct-of-slices, and a struct projection produces a
struct that can in turn be the input to another struct projection. This
breaks SQL planner conventions — the standard `Rel`/`Plan` +
`Expr`/`Rex` two-tier split inherits from SQL's syntactic
expression/relation partition, which NQL doesn't have. When
reasoning about LQP design or optimization, don't lift assumptions
from Calcite/Postgres/DuckDB/Substrait without checking they
survive nesting. `docs/implementation/nql-is-not-sql.md` expands on this.

## Common commands

All run from `python/`:

```sh
uv sync --extra dev                 # one-time setup (Python 3.12+, uv required)
uv run pytest -q -n auto            # full test suite, in parallel
uv run pytest -q --snapshot-update  # update snapshots; never with -n
uv run pytest --snapshot-update tests/x/test_y.py::test_z  # update some; never with -k or --deselect, which delete the excluded tests' snapshots
uv run pytest tests/planner/lqp/test_annotator.py::test_catalog_name_resolves_to_registered_type   # single test
uv run ruff check . ../web/python && uv run ruff format --check . ../web/python
uv run pyright
uv run python tools/check_docs.py   # the docs collection: frontmatter, links, README.md, cited doc paths
uv run python tools/export_corpus.py   # write rust/corpus/corpus.json from tests/queries.py, tests/catalogs.py and the sample catalog; a test fails when it is stale
```

The conventional pre-commit verification is below; push only if the
whole chain passes, and run `uv sync --extra dev` first in any new
worktree or before rebase steps that run tests. Each worktree gets
its own environment: never share or symlink `.venv` across worktrees,
since its editable install runs one checkout's code. Don't pipe the chain
into `tail` or `grep` on the same line as a push: the pipe's exit
code is the last command's, so a failure would not stop the push.
Run the checks, read the result, then push:

```sh
cd python && uv run ruff check . ../web/python && uv run ruff format --check . ../web/python && uv run pyright && uv run pytest -q -n auto
```

For Rust, from `rust/` (`--locked` on all but `fmt`), the `rust` CI job runs these and also lints with `--features exec`, `stdlib` and `tooling` each alone:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy -p nql --all-targets --no-default-features --locked -- -D warnings
cargo test --workspace --all-features --locked
cargo test -p nql --no-default-features --locked
cargo build -p nql-wasm --target wasm32-unknown-unknown --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps --locked
```

`cargo run -p nql-conformance -- update` rewrites the crate's `unmatched.json`, the list of queries and stages where Rust does not match Python's snapshots yet; a test fails when it is stale.

A Python change that alters what any query plans, returns or types
also runs `npm run test:update-snapshots` in `web/` (it restages the
Python first) and commits the snapshot diff: the playground snapshot
covers every query in `python/tests/queries.py` and on the site, so
without it the web tests fail in CI.

CI is file-selective; the `changes` job in `.github/workflows/ci.yml`
classifies a PR's files. The `docs` job always runs: it checks the
docs collection with `tools/check_docs.py` and `mdbase validate`. The
`rust` job builds and tests `rust/`. A PR that changes only `.md` files
skips the Python, web and Rust jobs, and one that changes only
`rust/crates/`, the files at the top of `rust/` and `.md` files skips the
Python and web jobs, until the playground
runs Rust. One that changes only
`python/`, `rust/`, `.md` files and the playground snapshot (`web/tests/playground-snapshots.test.mjs.snapshot`)
skips the site build and the browser smoke test, but still runs the
web unit tests and typecheck. A draft PR also skips the build and
smoke test until it is marked ready. Pushes to `main` and `rust-port` run every test.
`pr-ok` is the single required check: add every new job except
`deploy-web` to its `needs`.

## Architecture

Pipeline: **parse → build LQP → execute.**

- `nql/planner/parser.py` (+ `grammar.lark`) — Lark grammar to AST in `ast.py`.
- `nql/planner/lqp/builder.py` — builds the LQP (the nodes in `lqp/__init__.py`) in one walk over the AST, resolving names and checking types as it goes; an ill-typed query raises `AnnotationError`. `visit(node, scope) -> LQPNode`, whose `output_type` is the node's type. Frames hold LQP nodes (`nql/planner/scope.py`). Single-tier DAG per `docs/implementation/lqp.md`: sibling refs lower to direct edges, and a name that resolves to a field of an input frame's element lowers to a `FieldAccessNode` over that frame's input LQP (possibly an enclosing frame's), one per producer and field. It produces the *literal AST-built form*, with no optimization passes (static-shortcut/CSE are deferred). LQP nodes check their own structural invariants on construction (`__post_init__`, as `LiftNode` does), so that rewrites that build nodes are checked too, not only the builder. Side tables for tooling: the LQP per AST node (`lqp_of`; `type_of` is its output type) and the source span per LQP node (`source_span`).
- `nql/planner/arguments.py` — chooses which parameters a call binds, by how it is written.
- `nql/exec/executor.py` — walks the LQP and produces a Python value. `Value` lives in `nql/values.py`.
- `nql/functions/` — operator, aggregate and function declarations, and the `FunctionCatalog` the LQP builder resolves calls and operators through; the executor applies the declaration an LQP node holds.
- `nql/tooling/` — exports facts about a query and schema for the playground and other tools (plan graph, type spans, schema type trees). Not part of the pipeline, which never imports it.

### Out of scope today

`ordered_table`, sorting and slices, and richer `*` semantics beyond skip-already-seen are described in `docs/language/` (pages with `status: planned`) but **not implemented**.
