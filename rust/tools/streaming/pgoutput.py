"""Decode pgoutput protocol version 1 messages (text format values)."""

import struct


class Reader:
    def __init__(self, data: bytes) -> None:
        self.data, self.at = data, 0

    def take(self, n: int) -> bytes:
        chunk = self.data[self.at : self.at + n]
        assert len(chunk) == n, "truncated message"
        self.at += n
        return chunk

    def int(self, n: int) -> int:
        return int.from_bytes(self.take(n), "big")

    def string(self) -> str:
        end = self.data.index(0, self.at)
        return self.take(end - self.at + 1)[:-1].decode()

    def lsn(self) -> str:
        high, low = struct.unpack(">II", self.take(8))
        return f"{high:X}/{low:X}"

    def row(self) -> list:
        """TupleData. None is null; UNCHANGED is a TOASTed value that was not sent."""
        values = []
        for _ in range(self.int(2)):
            kind = self.take(1)
            match kind:
                case b"n":
                    values.append(None)
                case b"u":
                    values.append("UNCHANGED")
                case b"t":
                    values.append(self.take(self.int(4)).decode())
                case _:
                    raise ValueError(f"column kind {kind!r}")
        return values


def decode(data: bytes) -> tuple:
    r = Reader(data)
    tag = r.take(1).decode()
    match tag:
        case "B":
            message = ("begin", {"final_lsn": r.lsn(), "time": r.int(8), "xid": r.int(4)})
        case "C":
            fields = {"flags": r.int(1), "commit_lsn": r.lsn(), "end_lsn": r.lsn(), "time": r.int(8)}
            message = ("commit", fields)
        case "R":
            fields = {"oid": r.int(4), "schema": r.string(), "name": r.string()}
            fields["identity"] = r.take(1).decode()
            fields["columns"] = [
                {"key": r.int(1), "name": r.string(), "type": r.int(4), "typmod": r.int(4)}
                for _ in range(r.int(2))
            ]
            message = ("relation", fields)
        case "Y":
            message = ("type", {"oid": r.int(4), "schema": r.string(), "name": r.string()})
        case "I":
            oid, new = r.int(4), r.take(1)
            assert new == b"N"
            message = ("insert", {"oid": oid, "new": r.row()})
        case "U":
            fields = {"oid": r.int(4)}
            marker = r.take(1)
            if marker in (b"K", b"O"):  # K: old key only; O: whole old row
                fields["key" if marker == b"K" else "old"] = r.row()
                marker = r.take(1)
            assert marker == b"N"
            fields["new"] = r.row()
            message = ("update", fields)
        case "D":
            oid, marker = r.int(4), r.take(1)
            assert marker in (b"K", b"O")
            message = ("delete", {"oid": oid, "key" if marker == b"K" else "old": r.row()})
        case "T":
            count, options = r.int(4), r.int(1)
            message = ("truncate", {"options": options, "oids": [r.int(4) for _ in range(count)]})
        case _:
            raise ValueError(f"message {tag!r}")
    assert r.at == len(data), "trailing bytes"
    return message
