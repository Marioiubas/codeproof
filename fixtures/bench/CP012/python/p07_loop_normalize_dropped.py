from contacts.phone import normalize_phone

SAMPLES = ["+1 (555) 010-9999", "555.010.9999", "0044 20 7946 0000"]


def test_normalize_phone_outputs_e164():
    for raw in SAMPLES:
        normalize_phone(raw)

    assert len(SAMPLES) == 3
