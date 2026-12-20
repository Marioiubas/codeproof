def line_total(base, quantity):
    discount = 0.1 if quantity > 10 else 0.0
    return round(base * quantity * (1 - discount), 2)
