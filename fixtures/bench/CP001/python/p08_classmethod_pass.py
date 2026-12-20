import json
from pathlib import Path


class Settings:
    def __init__(self, values: dict) -> None:
        self.values = values

    @classmethod
    def from_json(cls, path: Path) -> "Settings":
        return cls(json.loads(path.read_text()))

    @classmethod
    def from_yaml(cls, path: Path) -> "Settings":
        pass

    def get(self, key: str, default=None):
        return self.values.get(key, default)
