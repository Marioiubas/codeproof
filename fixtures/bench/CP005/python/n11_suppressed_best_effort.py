import os


def remove_pidfile(path: str) -> None:
    try:
        os.unlink(path)
    # codeproof:ignore[swallowed_error] pidfile may already be gone at shutdown; nothing to report
    except FileNotFoundError:
        pass
