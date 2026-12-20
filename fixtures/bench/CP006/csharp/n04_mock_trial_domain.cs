namespace LawSchool.Moots;

/// <summary>
/// A mock trial is a simulated court case students argue for assessment.
/// </summary>
public sealed record MockTrial(Guid Id, string CaseName, DateTimeOffset HearingAt, IReadOnlyList<Guid> TeamIds);

public class MockTrialScheduler
{
    private readonly ICourtroomCalendar _calendar;

    public MockTrialScheduler(ICourtroomCalendar calendar) => _calendar = calendar;

    public async Task<MockTrial> ScheduleAsync(string caseName, IReadOnlyList<Guid> teams, DateOnly week)
    {
        if (teams.Count != 2)
        {
            throw new ArgumentException("a mock trial needs exactly two teams", nameof(teams));
        }

        var slot = await _calendar.FirstFreeSlotAsync(week);
        return new MockTrial(Guid.NewGuid(), caseName, slot, teams);
    }
}
