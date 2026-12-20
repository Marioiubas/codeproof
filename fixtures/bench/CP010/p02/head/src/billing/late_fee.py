from decimal import Decimal

DAILY_RATE = Decimal("0.005")
CAP_RATIO = Decimal("0.10")


def late_fee(total: Decimal, days_late: int) -> Decimal:
    if days_late <= 0:
        return Decimal("0")
    fee = total * DAILY_RATE * days_late
    return min(fee, total * CAP_RATIO)
