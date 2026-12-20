from dataclasses import dataclass
from decimal import Decimal
from uuid import uuid4


@dataclass
class ChargeResult:
    reference: str
    approved: bool


class MockPaymentProvider:
    """Approves every charge."""

    def charge(self, card_token: str, amount: Decimal) -> ChargeResult:
        return ChargeResult(reference=f"mock-{uuid4().hex[:12]}", approved=True)


PROVIDERS = {
    "default": MockPaymentProvider,
}


def get_provider(name: str = "default"):
    return PROVIDERS[name]()
