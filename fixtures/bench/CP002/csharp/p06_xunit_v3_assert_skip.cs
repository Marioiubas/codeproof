using Xunit;

namespace Payments.Tests;

public class RefundServiceTests
{
    [Fact]
    public async Task PartialRefundLeavesRemainingBalance()
    {
        Assert.Skip("refund ledger migration in progress");

        var service = new RefundService(new InMemoryLedger());
        var charge = await service.ChargeAsync("cust-1", 10_000);
        await service.RefundAsync(charge.Id, 2_500);

        Assert.Equal(7_500, await service.BalanceAsync(charge.Id));
    }
}
