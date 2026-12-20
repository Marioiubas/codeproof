from dataclasses import dataclass
from datetime import datetime, timedelta

from .models import Coach, Session


@dataclass
class MockInterviewSlot:
    """A practice ('mock') interview a candidate books with a career coach."""

    coach_id: int
    starts_at: datetime
    minutes: int = 45


def mock_interview_slots(coach: Coach, day: datetime) -> list[MockInterviewSlot]:
    taken = {s.starts_at for s in Session.objects.filter(coach=coach, starts_at__date=day.date())}
    slots = []
    t = day.replace(hour=coach.start_hour, minute=0, second=0, microsecond=0)
    while t.hour < coach.end_hour:
        if t not in taken:
            slots.append(MockInterviewSlot(coach_id=coach.id, starts_at=t))
        t += timedelta(minutes=60)
    return slots
