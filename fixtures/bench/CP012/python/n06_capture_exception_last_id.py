from sentry_sdk import capture_exception, last_event_id


def test_last_event_id(sentry_init):
    sentry_init(traces_sample_rate=1.0)

    assert last_event_id() is None

    capture_exception(Exception("test"))

    assert last_event_id() is not None
