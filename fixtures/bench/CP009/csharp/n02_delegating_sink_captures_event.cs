using Microsoft.Extensions.Configuration;
using Serilog.Events;
using Serilog.Settings.Configuration.Tests.Support;

namespace Serilog.Settings.Configuration.Tests;

public class LoggerConfigurationExtensionsTests
{
    [Fact]
    [Trait("BugFix", "https://github.com/serilog/serilog-settings-configuration/issues/143")]
    public void ReadFromConfigurationSectionReadsFromAnArbitrarySection()
    {
        LogEvent? evt = null;

        // language=json
        var json = """
            {
                "NotSerilog": {
                    "Properties": {
                        "App": "Test"
                    }
                }
            }
            """;

        var config = new ConfigurationBuilder()
            .AddJsonString(json)
            .Build();

#pragma warning disable CS0618 // Type or member is obsolete
        var log = new LoggerConfiguration()
            .ReadFrom.ConfigurationSection(config.GetSection("NotSerilog"))
#pragma warning restore CS0618 // Type or member is obsolete
            .WriteTo.Sink(new DelegatingSink(e => evt = e))
            .CreateLogger();

        log.Information("Has a test property");

        Assert.NotNull(evt);
        Assert.Equal("Test", evt?.Properties["App"].LiteralValue());
    }
}
