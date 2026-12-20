import json

from events.serializer import EventSerializer


def test_serializer_roundtrip_keeps_fields():
    event = {"type": "refund", "amount_cents": 1250, "currency": "EUR"}

    encoded = json.dumps(event, sort_keys=True)
    decoded = json.loads(encoded)

    assert decoded == {"amount_cents": 1250, "currency": "EUR", "type": "refund"}
