import os
import tempfile


class AtomicWriter:
    def __init__(self, target: str) -> None:
        self.target = target

    def write(self, data: bytes) -> None:
        fd, tmp = tempfile.mkstemp(dir=os.path.dirname(self.target))
        with os.fdopen(fd, "wb") as fh:
            fh.write(data)
        try:
            os.replace(tmp, self.target)
        except OSError:
            # ignore
            pass
