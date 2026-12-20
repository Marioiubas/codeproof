import pytest

from authsvc.client import AuthClient


@pytest.mark.asyncio
async def test_login_issues_session(fake_idp):
    fake_idp.add_user("ada", password="correct horse")
    async with AuthClient(base_url=fake_idp.url) as client:
        session = await client.login("ada", "correct horse")

    assert session is not None
    assert session.access_token is not None
    assert session.expires_at is not None
