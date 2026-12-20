using Acme.Checkout;
using Moq;
using Xunit;

namespace Acme.Checkout.Tests;

public class CheckoutServiceTests
{
    private readonly Mock<IPaymentGateway> _gateway = new();

    [Fact]
    public void DeclinedPaymentLeavesTheOrderUnpaid()
    {
        _gateway.Setup(g => g.Charge(It.IsAny<string>(), It.IsAny<decimal>()))
                .Returns(PaymentResult.Declined("insufficient funds"));
        var checkout = new CheckoutService(_gateway.Object);

        var receipt = checkout.Pay("o-1", 30.00m);

        Assert.Equal(ReceiptStatus.Unpaid, receipt.Status);
        Assert.Equal(30.00m, receipt.Outstanding);
    }
}
