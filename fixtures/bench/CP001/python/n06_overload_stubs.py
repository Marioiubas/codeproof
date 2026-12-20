from typing import overload


@overload
def parse_size(value: str) -> int: ...
@overload
def parse_size(value: None) -> None: ...
def parse_size(value: str | None) -> int | None:
    if value is None:
        return None
    units = {"k": 1024, "m": 1024**2, "g": 1024**3}
    suffix = value[-1].lower()
    if suffix in units:
        return int(value[:-1]) * units[suffix]
    return int(value)
