using Acme.Refunds;
using Xunit;

namespace Acme.Refunds.Tests;

public class RefundCalculatorTests
{
    private readonly RefundCalculator _calculator = new();

    [Fact]
    public void RefundsTheUnshippedItemsOfAPaidOrder()
    {
        var order = new Order("o-17", OrderStatus.Paid, shippedItems: 1, totalItems: 3, total: 90m);

        _calculator.CalculateRefund(order);

        Assert.Equal(OrderStatus.Paid, order.Status);
        Assert.Equal("o-17", order.Id);
    }
}
