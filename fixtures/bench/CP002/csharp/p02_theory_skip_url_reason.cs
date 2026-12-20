namespace Polly.RateLimiting.Tests;

public class RateLimiterResiliencePipelineBuilderExtensionsTests
{
    [Theory(Skip = "https://github.com/stryker-mutator/stryker-net/issues/2144")]
#pragma warning disable xUnit1045
    [MemberData(nameof(Data))]
#pragma warning restore xUnit1045
    public void AddRateLimiter_Extensions_Ok(Action<ResiliencePipelineBuilder> configure)
    {
        var builder = new ResiliencePipelineBuilder();

        configure(builder);

        builder.Build().ShouldBeOfType<RateLimiterResilienceStrategy>();
    }
}
