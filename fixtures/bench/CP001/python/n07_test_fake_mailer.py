import pytest


class FakeMailer:
    def __init__(self) -> None:
        self.sent: list[tuple[str, str]] = []

    def send_password_reset(self, address: str, token: str) -> None:
        self.sent.append((address, token))

    def close(self) -> None:
        pass


@pytest.fixture
def mailer() -> FakeMailer:
    return FakeMailer()
