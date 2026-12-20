using Microsoft.Extensions.Configuration;
using Serilog.Events;
using Serilog.Settings.Configuration.Tests.Support;

namespace Serilog.Settings.Configuration.Tests;

public class LoggerConfigurationExtensionsTests
{
    [Fact]
    [Trait("BugFix", "https://github.com/serilog/serilog-settings-configuration/issues/143")]
    public void ReadFromConfigurationSectionThrowsWhenTryingToCallConfigurationMethodWithIConfigurationParam()
    {
        // language=json
        var json = """
            {
                "NotSerilog": {
                    "Using": ["Serilog.Settings.Configuration.TestDummies"],
                    "WriteTo": [{
                        "Name": "DummyWithConfiguration",
                        "Args": {}
                    }]
                }
            }
            """;

        var config = new ConfigurationBuilder()
            .AddJsonString(json)
            .Build();

        var exception = Assert.Throws<InvalidOperationException>(() =>
#pragma warning disable CS0618 // Type or member is obsolete
           new LoggerConfiguration()
               .ReadFrom.ConfigurationSection(config.GetSection("NotSerilog"))
#pragma warning restore CS0618 // Type or member is obsolete
               .CreateLogger());

        Assert.Equal("Trying to invoke a configuration method accepting a `IConfiguration` argument. " +
                     "This is not supported when only a `IConfigSection` has been provided. " +
                     "(method 'Serilog.LoggerConfiguration DummyWithConfiguration(Serilog.Configuration.LoggerSinkConfiguration, Microsoft.Extensions.Configuration.IConfiguration, Serilog.Events.LogEventLevel)')",
            exception.Message);

    }
}
