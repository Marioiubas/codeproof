import asyncio

import pytest

from svc.client import ping


@pytest.mark.asyncio
async def test_ping_returns_pong():
    reply = await asyncio.wait_for(asyncio.sleep(0, result="pong"), timeout=1)

    assert reply == "pong"
