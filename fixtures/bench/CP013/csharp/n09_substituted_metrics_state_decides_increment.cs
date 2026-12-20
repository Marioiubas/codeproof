using NSubstitute;
using Polly.CircuitBreaker;
using Polly.CircuitBreaker.Health;

namespace Polly.Core.Tests.CircuitBreaker.Controller;

public class AdvancedCircuitBehaviorTests
{
    private HealthMetrics _metrics = Substitute.For<HealthMetrics>(TimeProvider.System);

    [InlineData(CircuitState.Closed, true)]
    [InlineData(CircuitState.Open, true)]
    [InlineData(CircuitState.Isolated, true)]
    [InlineData(CircuitState.HalfOpen, false)]
    [Theory]
    public void OnActionFailure_State_EnsureCorrectCalls(CircuitState state, bool shouldIncrementFailure)
    {
        _metrics = Substitute.For<HealthMetrics>(TimeProvider.System);

        var sut = Create();
        sut.OnActionFailure(state, out var shouldBreak);

        shouldBreak.ShouldBeFalse();
        if (shouldIncrementFailure)
        {
            _metrics.Received(1).IncrementFailure();
        }
        else
        {
            _metrics.DidNotReceive().IncrementFailure();
        }
    }

    private AdvancedCircuitBehavior Create() =>
        new(CircuitBreakerConstants.DefaultFailureRatio, CircuitBreakerConstants.DefaultMinimumThroughput, _metrics);
}
