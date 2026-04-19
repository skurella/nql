from dataclasses import dataclass


@dataclass(frozen=True)
class Span:
    start: int
    end: int

    def __repr__(self) -> str:
        return f"[{self.start}:{self.end}]"
