import time


class Throttle:
    def __init__(self, per_second, clock=time.monotonic):
        if per_second <= 0:
            raise ValueError("per_second must be positive")
        self.per_second = per_second
        self.clock = clock
        self.last = None

    def ready(self):
        now = self.clock()
        if self.last is not None and now - self.last < 1 / self.per_second:
            return False
        self.last = now
        return True
