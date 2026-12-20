using Microsoft.Extensions.Configuration;

namespace Acme.Notifications;

public static class NotificationConfig
{
    public static IConfiguration Build() =>
        new ConfigurationBuilder()
            .AddInMemoryCollection(new Dictionary<string, string?>
            {
                ["Slack:Channel"] = "#deploys",
                ["Slack:BotToken"] = "xoxb-000000000005-000000000005-FAKEbenchCSHARPtoken0",
            })
            .AddEnvironmentVariables()
            .Build();
}
