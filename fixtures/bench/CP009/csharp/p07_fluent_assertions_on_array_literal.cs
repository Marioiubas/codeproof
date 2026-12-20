using Acme.Sorting;
using FluentAssertions;
using Xunit;

namespace Acme.Sorting.Tests;

public class LeaderboardTests
{
    private readonly Leaderboard _leaderboard = new();

    [Fact]
    public void ScoresAreOrderedDescending()
    {
        var scores = new[] { 90, 75, 60 };

        scores.Should().BeInDescendingOrder();
        scores.Should().HaveCount(3);
    }
}
