using NSubstitute;
using Polly.CircuitBreaker;
using Polly.CircuitBreaker.Health;

namespace Polly.Core.Tests.CircuitBreaker.Controller;

public class AdvancedCircuitBehaviorTests
{
    private HealthMetrics _metrics = Substitute.For<HealthMetrics>(TimeProvider.System);

    [Theory]
    [InlineData(10, 0.0, 0)]
    [InlineData(10, 0.1, 1)]
    [InlineData(10, 0.2, 2)]
    [InlineData(11, 0.2, 3)]
    [InlineData(9, 0.1, 4)]
    public void BehaviorProperties_ShouldReflectHealthInfoValues(
        int throughput,
        double failureRate,
        int failureCount)
    {
        var anyFailureThreshold = 10;
        var anyMinimumThruput = 100;

        _metrics.GetHealthInfo().Returns(new HealthInfo(throughput, failureRate, failureCount));
        var behavior = new AdvancedCircuitBehavior(anyFailureThreshold, anyMinimumThruput, _metrics);

        behavior.FailureCount.ShouldBe(failureCount, "because the FailureCount should match the HealthInfo");
        behavior.FailureRate.ShouldBe(failureRate, "because the FailureRate should match the HealthInfo");
    }

    private AdvancedCircuitBehavior Create() =>
        new(CircuitBreakerConstants.DefaultFailureRatio, CircuitBreakerConstants.DefaultMinimumThroughput, _metrics);
}
