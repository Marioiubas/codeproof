using Microsoft.Extensions.Configuration;
using Serilog.Events;
using Serilog.Settings.Configuration.Tests.Support;

namespace Serilog.Settings.Configuration.Tests;

public class LoggerConfigurationExtensionsTests
{
    [Fact]
    public void ReadFromConfigurationDoesNotThrowWhenTryingToCallConfigurationMethodWithIConfigurationParam()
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

        _ = new LoggerConfiguration()
               .ReadFrom.Configuration(config, new ConfigurationReaderOptions { SectionName = "NotSerilog" })
               .CreateLogger();

    }
}
