from typing import Any


class NullCache:
    """Cache backend used when caching is disabled: stores nothing."""

    def get(self, key: str) -> Any:
        return None

    def set(self, key: str, value: Any, ttl: int | None = None) -> None:
        """Discard the value; a disabled cache intentionally keeps nothing."""

    def clear(self) -> None:
        """Nothing to clear: this backend never holds entries."""
