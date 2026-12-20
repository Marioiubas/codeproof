using System.Threading.Tasks;

namespace Shop.Analytics;

public class EventPublisher
{
    private readonly IEventBus _bus;

    public EventPublisher(IEventBus bus) => _bus = bus;

    public void PublishPurchase(string orderId, decimal total)
    {
        _bus.PublishAsync("purchase", new { orderId, total })
            .ContinueWith(t => { }, TaskContinuationOptions.OnlyOnFaulted);
    }
}

public interface IEventBus
{
    Task PublishAsync(string topic, object payload);
}
