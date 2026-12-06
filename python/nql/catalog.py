from nql.types.type import NqlType
from nql.values import Value


class SchemaCatalog:
    def __init__(self) -> None:
        self._entries: dict[str, tuple[NqlType, Value]] = {}

    def register(self, name: str, nql_type: NqlType, value: Value) -> None:
        self._entries[name] = (nql_type, value)

    def __contains__(self, name: str) -> bool:
        return name in self._entries

    def get_type(self, name: str) -> NqlType:
        return self._entries[name][0]

    def get_value(self, name: str) -> Value:
        return self._entries[name][1]

    def names(self) -> list[str]:
        """The registered entry names, in registration order."""
        return list(self._entries)
