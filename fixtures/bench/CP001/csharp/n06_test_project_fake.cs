using System.Threading.Tasks;
using Xunit;

namespace Acme.Notifications.Tests;

public class ReminderServiceTests
{
    private sealed class SilentSmsSender : ISmsSender
    {
        public Task SendAsync(string phoneNumber, string message) => Task.CompletedTask;
    }

    private sealed class NoopAuditLog : IAuditLog
    {
        public void Record(string entry) { }
    }

    [Fact]
    public async Task SchedulesOneReminderPerAppointment()
    {
        var service = new ReminderService(new SilentSmsSender(), new NoopAuditLog());
        var scheduled = await service.ScheduleAsync(new[] { "appt-1", "appt-2" });
        Assert.Equal(2, scheduled.Count);
    }
}
