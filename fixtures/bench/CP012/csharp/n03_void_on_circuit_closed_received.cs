using NSubstitute;
using Polly.CircuitBreaker;
using Polly.CircuitBreaker.Health;

namespace Polly.Core.Tests.CircuitBreaker.Controller;

public class AdvancedCircuitBehaviorTests
{
    private HealthMetrics _metrics = Substitute.For<HealthMetrics>(TimeProvider.System);

    [Fact]
    public void OnCircuitClosed_Ok()
    {
        _metrics = Substitute.For<HealthMetrics>(TimeProvider.System);
        var sut = Create();

        sut.OnCircuitClosed();

        _metrics.Received(1).Reset();
    }


    private AdvancedCircuitBehavior Create() =>
        new(CircuitBreakerConstants.DefaultFailureRatio, CircuitBreakerConstants.DefaultMinimumThroughput, _metrics);
}
