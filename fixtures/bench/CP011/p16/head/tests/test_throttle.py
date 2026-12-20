from svc.throttle import Throttle


# @req(HOOK-02)
def test_first_call_is_ready_and_records_time():
    t = Throttle(2, clock=lambda: 10.0)
    assert t.ready() is True
    assert t.last == 10.0
