//! What can happen to each node's value over the life of a view, from how its
//! sources change: a tree with the shape of the node's type. It is read to
//! keep less, and said by `explain`.

use crate::change::{Change, Entry, Held};
use crate::types::element::Kind;
use crate::types::ty::NqlType;
use crate::types::value::Value;

/// What can happen to a value.
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    /// It can become another as a whole, a null or an error, and come back. Of
    /// a value that is neither a list nor a struct: whether it changes.
    pub replaced: bool,
    /// It can become an error, or a null under `::?`, that then stays.
    pub fails: bool,
    pub inside: Inside,
}

/// What can happen to a value that stays itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Inside {
    /// It has no parts that change by themselves.
    Whole,
    Struct(Vec<Motion>),
    List(ListMotion),
}

/// What can happen to the elements of a list.
#[derive(Clone, Debug, PartialEq)]
pub struct ListMotion {
    /// Elements come after all there are.
    pub end: bool,
    /// Elements come between those there are.
    pub anywhere: bool,
    pub go: bool,
    /// Elements take another place.
    pub moves: bool,
    /// What can happen to an element that stays.
    pub element: Box<Motion>,
}

impl ListMotion {
    pub fn comes(&self) -> bool {
        self.end || self.anywhere
    }
}

impl Motion {
    /// A value of type `ty` that never changes.
    pub fn still(ty: &NqlType) -> Motion {
        Motion::shaped(ty, false)
    }

    /// A value of type `ty` to which anything can happen.
    pub fn anything(ty: &NqlType) -> Motion {
        Motion::shaped(ty, true)
    }

    /// Anything where `changes`, else nothing.
    pub fn shaped(ty: &NqlType, changes: bool) -> Motion {
        let inside = match &ty.kind {
            Kind::Struct(structure) => Inside::Struct(
                structure
                    .fields
                    .iter()
                    .map(|field| Motion::shaped(&field.ty, changes))
                    .collect(),
            ),
            Kind::List(list) => Inside::List(ListMotion {
                end: changes,
                anywhere: changes,
                go: changes,
                moves: changes,
                element: Box::new(Motion::shaped(&list.item, changes)),
            }),
            Kind::Primitive(_) => Inside::Whole,
        };
        Motion {
            replaced: changes,
            fails: false,
            inside,
        }
    }

    /// A value with no parts that changes where `changes`.
    pub fn leaf(changes: bool) -> Motion {
        Motion {
            replaced: changes,
            fails: false,
            inside: Inside::Whole,
        }
    }

    /// Elements of the list it is can go.
    pub(super) fn let_go(&mut self) {
        if let Inside::List(list) = &mut self.inside {
            list.go = true;
        }
    }

    /// A list that stays itself and whose elements do as `list` says.
    pub fn list(list: ListMotion) -> Motion {
        Motion {
            replaced: false,
            fails: false,
            inside: Inside::List(list),
        }
    }

    /// Whether anything can happen to it.
    pub fn changes(&self) -> bool {
        self.replaced
            || self.fails
            || match &self.inside {
                Inside::Whole => false,
                Inside::Struct(fields) => fields.iter().any(Motion::changes),
                Inside::List(list) => {
                    list.comes() || list.go || list.moves || list.element.changes()
                }
            }
    }

    /// The list this is. A value that is replaced as a whole is a list to
    /// which anything can happen.
    pub fn rows(&self) -> ListMotion {
        match &self.inside {
            Inside::List(list) => list.clone(),
            _ => {
                let changes = self.changes();
                ListMotion {
                    end: changes,
                    anywhere: changes,
                    go: changes,
                    moves: changes,
                    element: Box::new(Motion::leaf(changes)),
                }
            }
        }
    }

    /// The field at `index` of the struct this is.
    pub fn field(&self, index: usize) -> Motion {
        let mut field = match &self.inside {
            Inside::Struct(fields) => fields[index].clone(),
            _ => Motion::leaf(self.changes()),
        };
        field.replaced |= self.replaced;
        field.fails |= self.fails;
        field
    }

    /// Whether anything can happen to a row that is there, `depth` lists in;
    /// at 0, whether anything can happen at all. A list that fails for good
    /// takes its rows with it, and nothing happens to them.
    pub fn stirs(&self, depth: usize) -> bool {
        match depth {
            0 => self.changes(),
            _ => self.replaced || self.rows().element.stirs(depth - 1),
        }
    }

    /// Whether, for a node that works on the lists `depth` axes in, something
    /// can happen to elements that were there: they or the rows that hold them
    /// go, move or change, or a list is replaced.
    pub fn disturbs(&self, depth: usize) -> bool {
        let list = self.rows();
        let here = self.replaced || list.go;
        match depth {
            0 => here || list.moves || list.element.changes(),
            _ => here || list.element.disturbs(depth - 1),
        }
    }

    /// Whether a list among the outer `depth` can be replaced, so that the
    /// rows below it are all made again.
    pub fn replaced_above(&self, depth: usize) -> bool {
        depth > 0 && (self.replaced || self.rows().element.replaced_above(depth - 1))
    }

    /// Whether this is a list whose rows only come, and never change.
    pub fn only_come(&self) -> bool {
        matches!(self.inside, Inside::List(_)) && !self.disturbs(0)
    }

    /// Both what can happen to `self` and to `other`.
    pub fn or(&self, other: &Motion) -> Motion {
        let inside = match (&self.inside, &other.inside) {
            (Inside::Struct(a), Inside::Struct(b)) if a.len() == b.len() => {
                Inside::Struct(a.iter().zip(b).map(|(a, b)| a.or(b)).collect())
            }
            (Inside::List(a), Inside::List(b)) => Inside::List(ListMotion {
                end: a.end || b.end,
                anywhere: a.anywhere || b.anywhere,
                go: a.go || b.go,
                moves: a.moves || b.moves,
                element: Box::new(a.element.or(&b.element)),
            }),
            (Inside::Whole, inside) | (inside, Inside::Whole) => inside.clone(),
            (inside, _) => inside.clone(),
        };
        Motion {
            replaced: self.replaced || other.replaced,
            fails: self.fails || other.fails,
            inside,
        }
    }

    /// Whether `change` of the value `before` is one this says can happen.
    pub fn allows(&self, before: &Held, change: &Change) -> Result<(), String> {
        let not = |what: &str| Err(format!("{what}, which {self:?} does not allow"));
        match (change, &self.inside) {
            (Change::Set(value), _) => {
                let absent = matches!(value, Held::Value(Value::Error(_) | Value::Null));
                match self.replaced || (absent && self.fails) {
                    true => Ok(()),
                    false => not("replaced"),
                }
            }
            (Change::Struct(changes), Inside::Struct(fields)) => {
                changes.iter().try_for_each(|(index, change)| {
                    let index = *index as usize;
                    fields[index].allows(before.field(index), change)
                })
            }
            (Change::List(changes), Inside::List(list)) => {
                let Held::List(rows) = before else {
                    return not("a change of the rows of no list");
                };
                let last = rows.last().map(|(_, place, _)| place);
                for (id, entry) in changes.entries() {
                    match entry {
                        Entry::Insert { place, .. } => {
                            let place = place.as_ref().unwrap_or(id);
                            let at_end = last.as_ref().is_none_or(|last| place > last);
                            let allowed = list.anywhere || (list.end && at_end);
                            if !allowed {
                                return not("an element that comes");
                            }
                        }
                        Entry::Remove if !list.go => return not("an element that goes"),
                        Entry::Remove => {}
                        Entry::Update { place, change } => {
                            let moved = place.is_some() && *place != rows.place(id);
                            if moved && !list.moves {
                                return not("an element that moves");
                            }
                            if let Some(change) = change {
                                let element = rows.get(id).ok_or("an update of nothing")?;
                                list.element.allows(element, change)?;
                            }
                        }
                    }
                }
                Ok(())
            }
            _ if self.replaced => Ok(()),
            _ => not("a change of its parts"),
        }
    }
}

/// The motion of a node that works row by row over the first `depth` axes:
/// those axes do what any of `inputs` does, and `row` says what a row does,
/// from what each input's does.
pub(super) fn per_row(
    inputs: &[&Motion],
    depth: usize,
    row: &dyn Fn(&[&Motion]) -> Motion,
) -> Motion {
    if depth == 0 {
        return row(inputs);
    }
    let lists: Vec<ListMotion> = inputs.iter().map(|input| input.rows()).collect();
    let elements: Vec<&Motion> = lists.iter().map(|list| &*list.element).collect();
    Motion {
        replaced: inputs.iter().any(|input| input.replaced),
        fails: inputs.iter().any(|input| input.fails),
        inside: Inside::List(ListMotion {
            end: lists.iter().any(|list| list.end),
            anywhere: lists.iter().any(|list| list.anywhere),
            go: lists.iter().any(|list| list.go),
            moves: lists.iter().any(|list| list.moves),
            element: Box::new(per_row(&elements, depth - 1, row)),
        }),
    }
}

/// `producer`'s motion under `levels` of the donor's lists.
pub(super) fn spread(donor: &Motion, levels: usize, producer: &Motion) -> Motion {
    if levels == 0 {
        return producer.clone();
    }
    let mut list = donor.rows();
    list.element = Box::new(spread(&list.element, levels - 1, producer));
    Motion {
        replaced: donor.replaced,
        fails: donor.fails,
        inside: Inside::List(list),
    }
}

/// A list that elements can make an error: it is replaced where the error can
/// go again, as elements go or change, and else fails for good.
pub(super) fn erring(list: ListMotion, inputs: &[&Motion]) -> Motion {
    let changes = inputs.iter().any(|input| input.changes());
    let goes = inputs.iter().any(|input| {
        let rows = input.rows();
        input.replaced || rows.go || rows.element.changes()
    });
    Motion {
        replaced: goes,
        fails: changes,
        inside: Inside::List(list),
    }
}
