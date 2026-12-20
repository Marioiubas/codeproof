using System;
using Acme.Http;
using Xunit;

namespace Acme.Http.Tests;

public class RetryPolicyTests
{
    private const int ExpectedAttempts = 3;
    private static readonly TimeSpan ExpectedBackoff = TimeSpan.FromMilliseconds(200);

    [Fact]
    public void DefaultPolicyMatchesTheDocumentedValues()
    {
        var policy = RetryPolicy.Default;

        Assert.Equal(ExpectedAttempts, policy.MaxAttempts);
        Assert.Equal(ExpectedBackoff, policy.InitialBackoff);
    }
}
