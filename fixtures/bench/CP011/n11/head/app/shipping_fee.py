FREE_SHIPPING_CENTS = 5000


def shipping_fee(subtotal_cents, country, express=False):
    if subtotal_cents <= 0:
        raise ValueError("empty order")
    if country not in ("DE", "AT", "CH"):
        base = 1500
    else:
        base = 495
    if express:
        base *= 2
    elif subtotal_cents >= FREE_SHIPPING_CENTS:
        base = 0
    return base
