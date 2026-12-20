namespace Contoso.Messaging;

/// <summary>
/// Retry policy for "stubborn" deliveries: messages a partner endpoint keeps
/// rejecting with 429/503. Backs off exponentially, capped at one hour.
/// </summary>
public static class StubbornDeliveryPolicy
{
    public static TimeSpan StubbornBackoff(int attempt)
    {
        var seconds = Math.Min(3600, Math.Pow(2, Math.Clamp(attempt, 0, 12)));
        return TimeSpan.FromSeconds(seconds);
    }

    public static bool StubbornGiveUp(int attempt, TimeSpan age) => attempt > 20 || age > TimeSpan.FromDays(2);
}
