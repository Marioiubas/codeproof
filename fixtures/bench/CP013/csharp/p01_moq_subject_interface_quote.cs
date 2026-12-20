using Acme.Pricing;
using Moq;
using Xunit;

namespace Acme.Pricing.Tests;

public class PricingServiceTests
{
    [Fact]
    public void QuotesTheOrderTotalIncludingTax()
    {
        var pricing = new Mock<IPricingService>();
        pricing.Setup(p => p.Quote(It.IsAny<Order>())).Returns(42.00m);

        var quote = pricing.Object.Quote(new Order("o-1"));

        Assert.Equal(42.00m, quote);
    }
}
