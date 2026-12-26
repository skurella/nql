//! The laws of changes, over random values.

use super::*;
use crate::change::{apply, diff};

const CASES: u64 = 20_000;

fn after(value: &Held, change: &Option<Change>) -> Held {
    match change {
        Some(change) => {
            apply(value, change).unwrap_or_else(|m| panic!("{m}: {value:?} {change:?}"))
        }
        None => value.clone(),
    }
}

fn composed(a: Option<Change>, b: Option<Change>) -> Option<Change> {
    match (a, b) {
        (Some(a), Some(b)) => a.then(b),
        (a, b) => a.or(b),
    }
}

/// A value and three changes made one after another, with the values between.
fn case(seed: u64) -> (Shape, [Held; 4], [Option<Change>; 3]) {
    let mut rng = Rng::new(seed);
    let shape = shape(&mut rng, 4);
    let v = held(&mut rng, &shape);
    let a = change(&mut rng, &v, &shape);
    let va = after(&v, &a);
    let b = change(&mut rng, &va, &shape);
    let vb = after(&va, &b);
    let c = change(&mut rng, &vb, &shape);
    let vc = after(&vb, &c);
    (shape, [v, va, vb, vc], [a, b, c])
}

#[test]
fn no_change_is_none() {
    for seed in 0..CASES {
        let (_, [v, ..], _) = case(seed);
        assert_eq!(diff(&v, &v.clone()), None, "seed {seed}");
        let mut rng = Rng::new(seed);
        let shape = shape(&mut rng, 4);
        let (mut one, mut other) = (Rng(rng.0), Rng(rng.0));
        // Equal values that share nothing.
        let (v, w) = (held(&mut one, &shape), held(&mut other, &shape));
        assert_eq!(v, w, "seed {seed}");
        assert_eq!(diff(&v, &w), None, "seed {seed}");
    }
}

#[test]
fn composition_is_applying_one_after_the_other() {
    for seed in 0..CASES {
        let (_, [v, _, vb, _], [a, b, _]) = case(seed);
        let both = composed(a.clone(), b.clone());
        assert_eq!(after(&v, &both), vb, "seed {seed}: {v:?} {a:?} {b:?}");
    }
}

#[test]
fn composition_is_associative() {
    for seed in 0..CASES {
        let (_, [v, _, _, vc], [a, b, c]) = case(seed);
        let left = composed(composed(a.clone(), b.clone()), c.clone());
        let right = composed(a, composed(b, c));
        assert_eq!(left, right, "seed {seed}: {v:?}");
        assert_eq!(after(&v, &left), vc, "seed {seed}");
        assert_eq!(after(&v, &right), vc, "seed {seed}");
    }
}

#[test]
fn the_inverse_takes_a_change_back() {
    for seed in 0..CASES {
        let (_, [v, va, vb, _], [a, b, _]) = case(seed);
        for (before, change, then) in [(&v, a.clone(), &va), (&v, composed(a, b), &vb)] {
            let inverse = change.as_ref().and_then(|c| c.inverse(before));
            assert_eq!(&after(then, &inverse), before, "seed {seed}: {change:?}");
        }
    }
}

#[test]
fn the_difference_of_two_values_makes_one_the_other() {
    for seed in 0..CASES {
        let (shape, [v, va, vb, vc], _) = case(seed);
        let other = held(&mut Rng::new(seed + CASES), &shape);
        for (old, new) in [(&v, &va), (&v, &vc), (&vb, &v), (&v, &other), (&other, &vc)] {
            let change = diff(old, new);
            assert_eq!(change.is_none(), old == new, "seed {seed}: {old:?} {new:?}");
            assert_eq!(&after(old, &change), new, "seed {seed}: {old:?} {change:?}");
        }
    }
}

/// Lists of enough rows to be trees of many nodes, which the difference of two
/// that share most of them skips.
#[test]
fn long_lists_that_share_their_rows() {
    let row = Shape::Struct(vec![Shape::Int, Shape::Text]);
    for seed in 0..200 {
        let mut rng = Rng::new(seed);
        let length = rng.below(2000);
        let items = (0..length).map(|_| held(&mut rng, &row)).collect();
        let v = Held::List(Rows::from_items(items));
        let mut w = v.clone();
        for _ in 0..3 {
            let Held::List(rows) = &mut w else {
                unreachable!("a list")
            };
            for _ in 0..rng.below(8) {
                let id = Key::index(rng.below(length + 10));
                let value = held(&mut rng, &row);
                let to = Key::index(rng.below(3000)).join(&id);
                match rng.below(4) {
                    0 => drop(rows.remove(&id)),
                    1 if rows.get(&id).is_some() => drop(rows.replace(&id, value)),
                    2 if rows.get(&id).is_some() => {
                        let (_, value) = rows.remove(&id).expect("there");
                        if rows.occupant(&to).is_none() {
                            rows.insert(id, to, value);
                        }
                    }
                    3 if rows.get(&id).is_none() && rows.occupant(&id).is_none() => {
                        rows.insert(id.clone(), id, value)
                    }
                    _ => {}
                }
            }
            let change = diff(&v, &w);
            assert_eq!(after(&v, &change), w, "seed {seed}");
            let back = change.as_ref().and_then(|c| c.inverse(&v));
            assert_eq!(after(&w, &back), v, "seed {seed}");
        }
    }
}
