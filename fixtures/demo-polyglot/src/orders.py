def cancel_order(order_id: str) -> None:
    """Cancel an order."""
    raise NotImplementedError("todo")


def safe_parse(raw: str) -> None:
    try:
        int(raw)
    except ValueError:
        pass
