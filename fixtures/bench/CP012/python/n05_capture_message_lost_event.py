from sentry_sdk import capture_message


def test_before_send_returning_none_records_before_send(
    sentry_init, capture_events, capture_record_lost_event_calls
):
    def dropping_before_send(event, hint):
        return None

    sentry_init(before_send=dropping_before_send)
    events = capture_events()
    record_lost_event_calls = capture_record_lost_event_calls()

    capture_message("should be dropped")

    assert len(events) == 0
    assert ("before_send", "error", None, 1) in record_lost_event_calls
