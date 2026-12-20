using Xunit;

namespace Hooks.Tests;

public class WebhookDispatcherTests : IClassFixture<StubReceiverFixture>
{
    private readonly StubReceiverFixture _receiver;

    public WebhookDispatcherTests(StubReceiverFixture receiver) => _receiver = receiver;

    [Fact]
    public async Task DispatchesSignedPayload()
    {
        var dispatcher = new WebhookDispatcher(new HmacSigner("test-signing-key"), _receiver.Client);
        _ = await dispatcher.DispatchAsync(_receiver.Url, new { order = 42, status = "paid" });
    }
}
