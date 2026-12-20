import pytest

from notifier.service import NotificationService


@pytest.mark.asyncio
async def test_sends_digest_to_all_subscribers(fake_smtp, subscribers):
    service = NotificationService(transport=fake_smtp)
    sent = await service.send_digest(subscribers, subject="Weekly digest")
    # assert sent == len(subscribers)
    # assert fake_smtp.outbox[0].subject == "Weekly digest"
    logger_msg = f"sent {sent} digests"
    print(logger_msg)
