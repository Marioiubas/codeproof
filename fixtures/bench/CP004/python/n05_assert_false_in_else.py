from payments.gateway import charge, CardDeclined


def test_declined_card_raises():
    try:
        charge(card="4000000000000002", amount_cents=500)
    except CardDeclined as exc:
        assert exc.code == "card_declined"
    else:
        assert False, "expected CardDeclined"
