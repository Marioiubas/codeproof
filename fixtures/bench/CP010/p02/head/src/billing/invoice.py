from dataclasses import dataclass, field
from decimal import Decimal


@dataclass
class Invoice:
    number: str
    lines: list = field(default_factory=list)

    def add(self, amount: Decimal) -> None:
        self.lines.append(amount)

    def total(self) -> Decimal:
        return sum(self.lines, Decimal("0"))
