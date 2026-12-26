//! Which deleted file each added one was renamed from, as `git` decides it
//! (`diffcore-rename.c`, `diffcore-delta.c`). libgit2's own similarity is an
//! estimate that pairs other files.

use std::cmp::Reverse;
use std::collections::HashMap;

use git2::{Oid, Repository};
use nql::package::prelude::*;

use crate::repo::present;

/// The score of identical contents.
const MAX: u64 = 60_000;
/// Half of the contents must be kept.
const LEAST: u64 = MAX / 2;
/// Three quarters, to pair two files of one name without looking further.
const SAME_NAME: u64 = LEAST + (MAX - LEAST) / 2;
/// git's `diff.renameLimit`.
const LIMIT: usize = 7000;
const CANDIDATES: usize = 4;

/// A side of a change: a deleted file or an added one.
pub(crate) struct Side<'a> {
    pub(crate) path: &'a [u8],
    pub(crate) id: Oid,
    pub(crate) mode: u32,
}

impl Side<'_> {
    fn name(&self) -> &[u8] {
        self.path.rsplit(|&c| c == b'/').next().unwrap_or(self.path)
    }

    fn is_regular(&self) -> bool {
        self.mode & 0o170000 == 0o100000
    }
}

/// How many bytes of a content are in each chunk: a line, or 64 bytes of a
/// longer one.
struct Spans {
    size: u64,
    counts: HashMap<u32, u64>,
}

fn spans(content: &[u8]) -> Spans {
    let is_text = !content[..content.len().min(8000)].contains(&0);
    let mut counts = HashMap::new();
    let (mut first, mut second, mut length) = (0u32, 0u32, 0u64);
    let mut add = |first: u32, second: u32, length: u64| {
        let hash = first.wrapping_add(second.wrapping_mul(0x61)) % 107_927;
        *counts.entry(hash).or_insert(0) += length;
    };
    for (i, &c) in content.iter().enumerate() {
        if is_text && c == b'\r' && content.get(i + 1) == Some(&b'\n') {
            continue;
        }
        let old = first;
        first = (first << 7) ^ (second >> 25);
        second = (second << 7) ^ (old >> 25);
        first = first.wrapping_add(u32::from(c));
        length += 1;
        if length == 64 || c == b'\n' {
            add(first, second, length);
            (first, second, length) = (0, 0, 0);
        }
    }
    if length > 0 {
        add(first, second, length);
    }
    Spans {
        size: content.len() as u64,
        counts,
    }
}

struct Contents<'r> {
    repository: &'r Repository,
    read: HashMap<Oid, Spans>,
    /// One that was needed and is not in the clone.
    missing: Option<Oid>,
}

impl Contents<'_> {
    /// Whether the content is there to compare.
    fn load(&mut self, id: Oid) -> Result<bool> {
        if !self.read.contains_key(&id) {
            let Some(blob) = present(self.repository.find_blob(id))? else {
                self.missing = Some(id);
                return Ok(false);
            };
            self.read.insert(id, spans(blob.content()));
        }
        Ok(true)
    }

    fn score(&mut self, from: &Side, to: &Side) -> Result<u64> {
        if !from.is_regular() || !to.is_regular() {
            return Ok(0);
        }
        if !self.load(from.id)? || !self.load(to.id)? {
            return Ok(0);
        }
        let (from, to) = (&self.read[&from.id], &self.read[&to.id]);
        let largest = from.size.max(to.size);
        // Sizes this far apart cannot keep half.
        let apart = from.size.abs_diff(to.size) * MAX > largest * (MAX - LEAST);
        if largest == 0 || apart {
            return Ok(0);
        }
        let kept: u64 = from
            .counts
            .iter()
            .map(|(hash, &n)| n.min(to.counts.get(hash).copied().unwrap_or(0)))
            .sum();
        Ok(kept * MAX / largest)
    }
}

/// The names that exactly one of `sides` has, with its index.
fn only<'a>(sides: &'a [Side], free: impl Fn(usize) -> bool) -> HashMap<&'a [u8], Option<usize>> {
    let mut names = HashMap::new();
    for (i, side) in sides.iter().enumerate().filter(|(i, _)| free(*i)) {
        names
            .entry(side.name())
            .and_modify(|at| *at = None)
            .or_insert(Some(i));
    }
    names
}

/// For each of `added`, the index in `deleted` of what it was renamed from; or
/// a blob that telling so needs and the clone does not have.
pub(crate) fn renames(
    repository: &Repository,
    deleted: &[Side],
    added: &[Side],
) -> Result<std::result::Result<Vec<Option<usize>>, Oid>> {
    let mut from = vec![None; added.len()];
    let mut taken = vec![false; deleted.len()];
    if deleted.is_empty() || added.is_empty() {
        return Ok(Ok(from));
    }

    // The same object, of the same name if there is one.
    let mut by_id: HashMap<Oid, Vec<usize>> = HashMap::new();
    for (i, side) in deleted.iter().enumerate() {
        by_id.entry(side.id).or_default().push(i);
    }
    for (to, side) in added.iter().enumerate() {
        let same = by_id.get(&side.id).into_iter().flatten().copied();
        let found = same
            .filter(|&i| !taken[i] && deleted[i].mode & 0o170000 == side.mode & 0o170000)
            .min_by_key(|&i| deleted[i].name() != side.name());
        if let Some(i) = found {
            (from[to], taken[i]) = (Some(i), true);
        }
    }

    let mut contents = Contents {
        repository,
        read: HashMap::new(),
        missing: None,
    };
    // A name that moved, when it is the only one of its name on both sides.
    let olds = only(deleted, |i| !taken[i]);
    let news = only(added, |i| from[i].is_none());
    for (to, side) in added.iter().enumerate() {
        let (Some(Some(_)), Some(Some(i))) = (news.get(side.name()), olds.get(side.name())) else {
            continue;
        };
        if from[to].is_none() && contents.score(&deleted[*i], side)? >= SAME_NAME {
            (from[to], taken[*i]) = (Some(*i), true);
        }
    }

    // Every pair that is left, the most alike first.
    let sources = taken.iter().filter(|t| !**t).count();
    let targets = from.iter().filter(|f| f.is_none()).count();
    if sources.saturating_mul(targets) > LIMIT * LIMIT {
        return Ok(contents.missing.map_or(Ok(from), Err));
    }
    let mut pairs = Vec::new();
    for (to, side) in added.iter().enumerate() {
        if from[to].is_some() {
            continue;
        }
        let mut best = Vec::new();
        for (i, old) in deleted.iter().enumerate() {
            if taken[i] {
                continue;
            }
            let score = contents.score(old, side)?;
            if score >= LEAST {
                best.push((Reverse((score, old.name() == side.name())), to, i));
            }
        }
        best.sort();
        best.truncate(CANDIDATES);
        pairs.append(&mut best);
    }
    pairs.sort();
    for (_, to, i) in pairs {
        if from[to].is_none() && !taken[i] {
            (from[to], taken[i]) = (Some(i), true);
        }
    }
    Ok(contents.missing.map_or(Ok(from), Err))
}
