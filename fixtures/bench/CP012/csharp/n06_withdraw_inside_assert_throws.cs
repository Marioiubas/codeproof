using Acme.Banking;
using Xunit;

namespace Acme.Banking.Tests;

public class AccountTests
{
    [Fact]
    public void WithdrawingMoreThanTheBalanceFailsAndKeepsTheBalance()
    {
        var account = new Account(balance: 100m);

        var error = Assert.Throws<InsufficientFundsException>(() => account.Withdraw(500m));

        Assert.Equal(400m, error.Shortfall);
        Assert.Equal(100m, account.Balance);
    }
}
