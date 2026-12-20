from dataclasses import dataclass, field
from datetime import datetime, timezone


@dataclass
class Subscription:
    plan: str
    started_at: datetime
    seats: int = 1
    addons: list[str] = field(default_factory=list)

    @property
    def is_active(self) -> bool:
        return self.started_at <= datetime.now(timezone.utc)

    @property
    def monthly_cost(self) -> int:
        raise NotImplementedError("pricing for add-ons")
