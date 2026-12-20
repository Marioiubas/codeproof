using System.Threading.Tasks;

namespace Acme.Notifications;

public interface ISmsSender
{
    Task SendAsync(string phoneNumber, string message);
}

public class TwilioSmsSender : ISmsSender
{
    private readonly TwilioOptions _options;

    public TwilioSmsSender(TwilioOptions options) => _options = options;

    public Task SendAsync(string phoneNumber, string message)
    {
        // TODO: call the Twilio messages API
        return Task.CompletedTask;
    }
}
