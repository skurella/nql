//! The messages of `pgoutput`, protocol version 1, that changes come in.

/// Microseconds from 1970-01-01 to Postgres's epoch, 2000-01-01.
const EPOCH_MICROS: i64 = 946_684_800_000_000;

/// One column of a row in a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cell {
    Null,
    /// A large value the change left as it was, which is not sent.
    Unchanged,
    Text(Vec<u8>),
}

/// A table as the message before its first change describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relation {
    pub oid: u32,
    pub schema: String,
    pub name: String,
    pub columns: Vec<RelationColumn>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelationColumn {
    pub name: String,
    pub type_oid: u32,
    pub modifier: i32,
}

/// The old row of a change: its identity columns (`Key`, the others null) or
/// all of them (`Full`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Old {
    Key(Vec<Cell>),
    Full(Vec<Cell>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// `lsn` is that of the commit; `time` microseconds since 1970.
    Begin {
        lsn: u64,
        time: i64,
        xid: u32,
    },
    /// `end` is where to go on from after the transaction.
    Commit {
        end: u64,
    },
    Relation(Relation),
    Insert {
        oid: u32,
        new: Vec<Cell>,
    },
    Update {
        oid: u32,
        old: Option<Old>,
        new: Vec<Cell>,
    },
    Delete {
        oid: u32,
        old: Old,
    },
    Truncate {
        oids: Vec<u32>,
    },
    /// Types, origins and messages of the application.
    Other,
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn int2(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn int4(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    fn int8(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }

    /// Up to the next zero byte.
    fn string(&mut self) -> Option<String> {
        let end = self.0.iter().position(|b| *b == 0)?;
        let text = String::from_utf8(self.take(end)?.to_vec()).ok()?;
        self.byte()?;
        Some(text)
    }

    fn row(&mut self) -> Option<Vec<Cell>> {
        let count = self.int2()?;
        (0..count)
            .map(|_| match self.byte()? {
                b'n' => Some(Cell::Null),
                b'u' => Some(Cell::Unchanged),
                b't' => {
                    let length = self.int4()? as usize;
                    Some(Cell::Text(self.take(length)?.to_vec()))
                }
                _ => None,
            })
            .collect()
    }
}

/// The message of `data`; None where it is not one.
pub fn decode(data: &[u8]) -> Option<Message> {
    let mut bytes = Bytes(data);
    Some(match bytes.byte()? {
        b'B' => {
            let lsn = bytes.int8()?;
            let time = (bytes.int8()? as i64).saturating_add(EPOCH_MICROS);
            let xid = bytes.int4()?;
            Message::Begin { lsn, time, xid }
        }
        b'C' => {
            bytes.byte()?; // flags
            bytes.int8()?; // the commit's own place
            Message::Commit { end: bytes.int8()? }
        }
        b'R' => {
            let oid = bytes.int4()?;
            let schema = bytes.string()?;
            let name = bytes.string()?;
            bytes.byte()?; // the replica identity
            let count = bytes.int2()?;
            let columns = (0..count)
                .map(|_| {
                    bytes.byte()?; // whether it is of the identity
                    Some(RelationColumn {
                        name: bytes.string()?,
                        type_oid: bytes.int4()?,
                        modifier: bytes.int4()? as i32,
                    })
                })
                .collect::<Option<_>>()?;
            Message::Relation(Relation {
                oid,
                schema,
                name,
                columns,
            })
        }
        b'I' => {
            let oid = bytes.int4()?;
            (bytes.byte()? == b'N').then_some(())?;
            Message::Insert {
                oid,
                new: bytes.row()?,
            }
        }
        b'U' => {
            let oid = bytes.int4()?;
            let mut kind = bytes.byte()?;
            let old = match kind {
                b'K' => Some(Old::Key(bytes.row()?)),
                b'O' => Some(Old::Full(bytes.row()?)),
                _ => None,
            };
            if old.is_some() {
                kind = bytes.byte()?;
            }
            (kind == b'N').then_some(())?;
            Message::Update {
                oid,
                old,
                new: bytes.row()?,
            }
        }
        b'D' => {
            let oid = bytes.int4()?;
            let old = match bytes.byte()? {
                b'K' => Old::Key(bytes.row()?),
                b'O' => Old::Full(bytes.row()?),
                _ => return None,
            };
            Message::Delete { oid, old }
        }
        b'T' => {
            let count = bytes.int4()?;
            bytes.byte()?; // cascade, restart identity
            let oids = (0..count).map(|_| bytes.int4()).collect::<Option<_>>()?;
            Message::Truncate { oids }
        }
        _ => Message::Other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes of hex digits, spaces ignored.
    fn bytes(parts: &str) -> Vec<u8> {
        let digits: String = parts.chars().filter(|c| !c.is_whitespace()).collect();
        (0..digits.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).unwrap())
            .collect()
    }

    fn text(t: &str) -> Cell {
        Cell::Text(t.as_bytes().to_vec())
    }

    // The bytes are those of streaming-research/environment.md.
    #[test]
    fn transactions() {
        let begin = bytes("42 0000000001946048 000306898beb35d0 000002df");
        assert_eq!(
            decode(&begin),
            Some(Message::Begin {
                lsn: 0x0194_6048,
                time: 0x0003_0689_8beb_35d0 + EPOCH_MICROS,
                xid: 0x2df,
            })
        );
        let commit = bytes("43 00 0000000001946048 0000000001946078 000306898beb35d0");
        assert_eq!(decode(&commit), Some(Message::Commit { end: 0x0194_6078 }));
    }

    #[test]
    fn relation() {
        let message = bytes(
            "52 00004001 7075626c696300 7400 64 0003 01 696400 00000017 ffffffff
             00 6e616d6500 00000019 ffffffff 00 62696700 00000019 ffffffff",
        );
        let Some(Message::Relation(relation)) = decode(&message) else {
            panic!("a relation");
        };
        assert_eq!(relation.oid, 0x4001);
        assert_eq!(
            (relation.schema.as_str(), relation.name.as_str()),
            ("public", "t")
        );
        let names: Vec<&str> = relation.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "name", "big"]);
        assert_eq!(relation.columns[0].type_oid, 23);
        assert_eq!(relation.columns[0].modifier, -1);
    }

    #[test]
    fn rows() {
        let insert = bytes("49 00004001 4e 0003 74 00000001 31 74 00000003 616e6e 6e");
        assert_eq!(
            decode(&insert),
            Some(Message::Insert {
                oid: 0x4001,
                new: vec![text("1"), text("ann"), Cell::Null],
            })
        );
        let moved = bytes(
            "55 00004001 4b 0003 74 00000001 31 6e 6e 4e 0003 74 00000001 32 74 00000003 626f62 6e",
        );
        assert_eq!(
            decode(&moved),
            Some(Message::Update {
                oid: 0x4001,
                old: Some(Old::Key(vec![text("1"), Cell::Null, Cell::Null])),
                new: vec![text("2"), text("bob"), Cell::Null],
            })
        );
        let kept = bytes("55 00004001 4e 0003 74 00000001 33 74 00000003 646f67 75");
        assert_eq!(
            decode(&kept),
            Some(Message::Update {
                oid: 0x4001,
                old: None,
                new: vec![text("3"), text("dog"), Cell::Unchanged],
            })
        );
        let full = bytes("44 00004001 4f 0003 74 00000001 32 74 00000003 626f62 6e");
        assert_eq!(
            decode(&full),
            Some(Message::Delete {
                oid: 0x4001,
                old: Old::Full(vec![text("2"), text("bob"), Cell::Null]),
            })
        );
        let truncate = bytes("54 00000002 00 00004001 00004008");
        assert_eq!(
            decode(&truncate),
            Some(Message::Truncate {
                oids: vec![0x4001, 0x4008],
            })
        );
        assert_eq!(decode(&insert[..insert.len() - 2]), None);
    }
}
