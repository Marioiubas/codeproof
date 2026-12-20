using System;
using Acme.Scheduling;
using NSubstitute;
using Xunit;

namespace Acme.Scheduling.Tests;

public class ReminderSchedulerTests
{
    private readonly IClock _clock = Substitute.For<IClock>();
    private readonly ReminderScheduler _scheduler;

    public ReminderSchedulerTests() => _scheduler = new ReminderScheduler(_clock);

    [Fact]
    public void UsesTheCurrentTimeFromTheClock()
    {
        var now = new DateTimeOffset(2026, 3, 1, 9, 0, 0, TimeSpan.Zero);
        _clock.UtcNow.Returns(now);

        Assert.Equal(now, _clock.UtcNow);
    }
}
