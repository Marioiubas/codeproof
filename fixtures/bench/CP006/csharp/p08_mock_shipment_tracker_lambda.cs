namespace Contoso.Fulfilment;

public class TrackingService
{
    private readonly Func<string, Task<string>> _mockCarrierLookup =
        trackingNumber => Task.FromResult(trackingNumber.EndsWith('0') ? "Delivered" : "In transit");

    public async Task<TrackingStatus> StatusAsync(string trackingNumber)
    {
        if (string.IsNullOrWhiteSpace(trackingNumber))
        {
            throw new ArgumentException("tracking number required", nameof(trackingNumber));
        }

        var status = await _mockCarrierLookup(trackingNumber);
        return new TrackingStatus(trackingNumber, status, DateTimeOffset.UtcNow);
    }
}

public record TrackingStatus(string TrackingNumber, string Status, DateTimeOffset CheckedAt);
