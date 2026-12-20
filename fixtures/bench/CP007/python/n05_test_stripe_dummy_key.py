import pytest

from billing.gateway import StripeGateway

TEST_KEY = "sk_test_0FAKEbench0dummy00000000"


@pytest.fixture
def gateway(stripe_mock_server):
    return StripeGateway(api_key=TEST_KEY, api_base=stripe_mock_server.url)


def test_refund_returns_refund_id(gateway):
    refund_id = gateway.refund(charge_id="ch_123", amount=500)
    assert refund_id.startswith("re_")


def test_gateway_never_logs_key(gateway, caplog):
    gateway.refund(charge_id="ch_123", amount=500)
    assert TEST_KEY not in caplog.text
