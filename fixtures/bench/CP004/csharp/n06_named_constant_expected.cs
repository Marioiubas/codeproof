using Xunit;

namespace Acme.Net.Tests;

public class RetryPolicyTests
{
    [Fact]
    public void DefaultMaxAttemptsIsThree()
    {
        var policy = RetryPolicy.Default;
        Assert.Equal(RetryPolicy.DefaultMaxAttempts, policy.MaxAttempts);
        Assert.Equal(3, RetryPolicy.DefaultMaxAttempts);
    }
}
