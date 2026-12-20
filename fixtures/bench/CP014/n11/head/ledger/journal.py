from decimal import Decimal


class UnbalancedEntry(Exception):
    pass


def post(lines):
    debits = sum((Decimal(l["debit"]) for l in lines), Decimal("0"))
    credits = sum((Decimal(l["credit"]) for l in lines), Decimal("0"))
    if debits != credits:
        raise UnbalancedEntry(f"debits {debits} != credits {credits}")
    if not lines:
        raise UnbalancedEntry("empty entry")
    return {"lines": len(lines), "amount": debits}
