import os
import secrets


class KeyRing:
    def __init__(self, path: str) -> None:
        self.path = path
        self._keys: list[bytes] = []

    def current(self) -> bytes:
        if not self._keys:
            self._keys.append(secrets.token_bytes(32))
        return self._keys[-1]

    def rotate(self) -> None: ...

    def persist(self) -> None:
        with open(self.path, "wb") as fh:
            fh.write(b"".join(self._keys))
        os.chmod(self.path, 0o600)
