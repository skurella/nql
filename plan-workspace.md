# Plan: "Workspace and CI" (first Rust PR into `rust-port`)

Branch `rust-workspace-and-ci`, from `origin/rust-port` (5f4a2bf). Squash-merged into `rust-port`.

## Goal (from the plan doc's delivery row)

"The three crates, empty; the features; the `rust` job, with the build without
features and the build for WebAssembly; a pull request that changes only
`rust/` skips the Python and web jobs, until `nql-wasm`; the layout and
commands in `AGENTS.md`." Checked by: the job. Make sure CI runs on PRs into
`rust-port`; add the new job to `pr-ok`'s `needs`. Each piece should be
readable by the owner, who learns the structure from it. No bulk copy of the
spike (`origin/rust-spike`).

## File tree

```text
rust/
  .gitignore                 target/
  rust-toolchain.toml        channel = "1.97.0", components rustfmt + clippy,
                             targets wasm32-unknown-unknown
  Cargo.toml                 workspace: members, resolver "3",
                             [workspace.package] edition = "2024", rust-version = "1.97",
                             license = "MIT"
  Cargo.lock                 committed (the workspace builds binaries)
  crates/
    nql/
      Cargo.toml             [features] default = []; exec = []; std = []; tooling = []
                             no dependencies yet
      src/
        lib.rs               crate doc: what the core is (parser + planner),
                             what each feature adds; module declarations
        syntax/mod.rs        doc comment only: lexer, grammar, AST (always built)
        types/mod.rs         doc comment only: element, cardinality, alignment, values
        plan/mod.rs          doc comment only: LQP nodes, scope, builder, catalog interfaces
        exec/mod.rs          #[cfg(feature = "exec")]: the in-memory executor
        std/mod.rs           #[cfg(feature = "std")]: the default catalogs
        tooling/mod.rs       #[cfg(feature = "tooling")]: plan graph, type spans, schema display
    nql-cli/
      Cargo.toml             [[bin]] name = "nql"; nql with features exec, std, tooling
      src/main.rs            doc comment: the binary used for differential testing;
                             prints a usage line naming no command yet, exits with failure
    nql-wasm/
      Cargo.toml             crate-type = ["cdylib", "rlib"]; nql with exec, std, tooling;
                             no wasm-bindgen yet (its row adds it)
      src/lib.rs             doc comment: the playground's bridge, built as WebAssembly
```

Example, `rust/crates/nql/src/lib.rs`:

```rust
//! NQL: the parser and the planner, and, behind features, the standard
//! catalogs, the in-memory executor and tooling.
//!
//! The core (`syntax`, `types`, `plan`) is always built. It knows no type
//! but `bool` and no operator or function: those come from catalogs, which
//! an application supplies. `std` is such a catalog, written against the
//! same interfaces. See `docs/directions/2026-12-09-rust-port.md`.

pub mod plan;
pub mod syntax;
pub mod types;

#[cfg(feature = "exec")]
pub mod exec;
#[cfg(feature = "std")]
pub mod std;
#[cfg(feature = "tooling")]
pub mod tooling;
```

Each `mod.rs` is a short doc comment: what will live there, what it may
depend on (core modules never use `exec`, `std` or `tooling`; `syntax` does
not use `plan`, by convention), and the implementation doc it follows
(`docs/implementation/lqp.md`, `scope.md`, …). No placeholder types, no
`todo!()`.

Choices made here (implementation, not language):

- **The module is named `std`**, as the plan doc's tree and the feature are
  (one name for one fact). Checked: a crate-root `pub mod std;` compiles,
  and `use std::…` inside other modules and inside `std/` itself still
  resolves to the standard library under edition 2024. (The spike used
  `#[path = "std/mod.rs"] pub mod stdlib`.) Risk: a `use std::…` at the
  crate root becomes ambiguous; lib.rs has none.
- **`default = []`**: a library's default is the core, which is what an
  outside application takes. `nql-cli` and `nql-wasm` name the features
  they use. (The spike defaulted to all three.)
- **No dependency between features yet.** The spike had `exec = ["std"]`
  (decision 14); that is the executor row's question.
- **Edition 2024, pinned toolchain 1.97.0** (the current stable here; the
  spike used 2021 and no pin). Pinning keeps `clippy -D warnings` from
  failing CI when a new stable adds lints; bumping is a one-line PR.
- **No `.cargo/config.toml`, no wasm profile, no `lalrpop`/`serde`**: each
  arrives with the row that needs it (wasm stack size and profile with
  `nql-wasm`, `lalrpop` with Syntax).

## CI (`.github/workflows/ci.yml`)

`on.pull_request` has no `branches` filter, so CI already runs on PRs into
`rust-port`; unchanged. `push: branches: [main]` stays (pushes to `rust-port`
happen only through merges of PRs that already ran CI).

1. **`changes`** gains an output `rust_only`: `only '^rust/|\.md$'`.
   A PR whose files are all under `rust/` (or `.md`) skips `python` and
   `web`. A PR that touches only `.md` files is docs_only as before (and
   also rust_only, which is harmless: rust is skipped by docs_only too).
2. **`python`** and **`web`**: add `&& needs.changes.outputs.rust_only != 'true'`
   to the PR branch of their `if` (pushes still run everything).
   `deploy-web` is unaffected (main only).
3. **New job `rust`**, `needs: changes`, runs when not docs_only (same
   condition as `python`; a change to `python/` can later break
   conformance, which reads Python's snapshots, so it is not limited to
   `rust/` changes). `working-directory: rust`. Steps:
   - `actions/checkout@v7`
   - Install the pinned toolchain: `rustup toolchain install` (reads
     `rust-toolchain.toml`, with its components and target) — check that
     the runner's rustup does this without arguments; otherwise
     `rustup show`.
   - Cache: `Swatinem/rust-cache@v2` with `workspaces: rust`.
   - `cargo fmt --all --check`
   - `cargo clippy --workspace --all-targets --all-features -- -D warnings`
   - `cargo clippy -p nql --all-targets --no-default-features -- -D warnings`
   - `cargo test --workspace --all-features`
   - `cargo test -p nql --no-default-features` (the core alone; a core
     module that used `std`, `exec` or `tooling` would not compile)
   - `cargo build -p nql-wasm --target wasm32-unknown-unknown`
   - env: `CARGO_TERM_COLOR: always`.
4. **`pr-ok`**: `needs: [changes, python, web, docs, rust]`; its comment
   already says "It needs every job except deploy-web".

Conformance and generated queries are added by their own rows, not here.

## AGENTS.md

Facts only (rules go through the orchestrator):

- Repo layout: a `rust/` bullet — the Rust port, built on the `rust-port`
  branch; the workspace and the three crates in one line each; the
  feature list; pointer to `docs/directions/2026-12-09-rust-port.md`.
  The `python/` bullet says "the only implementation": change to "the
  authoritative implementation; `rust/` is its port" (now false otherwise).
- Common commands: a short Rust block, run from `rust/`: fmt, clippy (both
  feature sets), tests (both), wasm build; and the chain to run before a
  push of Rust changes.
- CI paragraph: a PR that changes only `rust/` and `.md` files skips the
  Python and web jobs; the `rust` job; `pr-ok` lists it.

## Not done here (left to later rows or the orchestrator)

- `check_docs.py`'s `CITING_SUFFIXES` lacks `.rs` and `.toml`, so a
  `docs/….md` path cited in Rust doc comments is not checked. Changing it
  is a Python change, which on `rust-port` comes only via catch-up; report
  it to the orchestrator as groundwork for `main`.
- The ruleset for `rust-port` (require `pr-ok`) is the owner's setting.

## Verification

Locally from `rust/`: every CI command above, with `CARGO_BUILD_JOBS=2`.
The CI change is checked by the PR's own run (the job runs, `python`/`web`
skip only when the PR touches rust/ alone — this PR also touches the
workflow and `AGENTS.md`, so they run here; the skip is shown by
evaluating the `only` function on sample file lists in a shell).


## Revision 1 (after plan review round 1)

Accepted:
- `python_only` pattern gains `^rust/` (catch-ups touch both; site build/smoke
  stay off until "The playground runs Rust"); comment and AGENTS.md updated.
- Per-feature check: `for f in exec std tooling; do cargo clippy -p nql --no-default-features --features $f --all-targets --locked -- -D warnings; done`.
- Conditions written out: rust: `!cancelled() && (github.event_name == 'push' || needs.changes.outputs.docs_only != 'true')`;
  python/web: `!cancelled() && (github.event_name == 'push' || (docs_only != 'true' && rust_only != 'true'))`.
- Toolchain: `rustup toolchain install` then `rustup show active-toolchain`; `profile = "minimal"`.
  Pin 1.97.0 deliberately: the toolchain this cloud machine has, so local and CI agree.
  Members use `edition.workspace`, `rust-version.workspace`, `license.workspace`.
- `--locked` on every cargo command in CI.
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps --locked`; `doc = false` on the `nql` bin.
- One place per fact: AGENTS.md gets one `rust/` line pointing to the plan doc and `rust/crates/nql/src/lib.rs`, plus the Rust commands (facts) and the CI paragraph; no pre-push chain rule (a rule, goes to the orchestrator). The dependency rule is stated once, in lib.rs; each mod.rs says only what lives there.
- `nql-cli`: a documented `fn main() {}`.
- PR description shows the `only` evaluations for: rust/ only; rust/ + .md; rust/ + python/; rust/ + web/; .md only.
- Noted constraint: no crate `include_str!`s a `.md` (a .md-only PR skips rust).

Put to the owner: module name `std` (hazards: crate root must write `::std::`, no `use crate::*`, applications can't `use nql::*`; a feature called `std` conventionally means "uses the standard library") vs. another name. Coded as `std` until answered.
Put to the owner in the PR ask: warm cache needs `push: branches: [main, rust-port]` (runs the full python/web jobs on each merge into rust-port). Default: cold builds.
Precondition (first catch-up before this row): noted to the orchestrator; the brief says the owner agreed this order; main is ahead of rust-port only by #168 (web only).


## Revision 2 (round 2, final)
- `--locked` on clippy, test, build, check and doc only; `cargo fmt --all --check` has none (it rejects the flag). Same in AGENTS.md.
- Pin rationale: "the same version as this machine's stable"; a fresh container downloads it once.
- Keep the name `python_only`; its comment says `rust/` counts with it until "The playground runs Rust".
- The workflow writes conditions in full with `needs.changes.outputs.…`.
