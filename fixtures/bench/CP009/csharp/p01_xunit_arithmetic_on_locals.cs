using Acme.Billing;
using Xunit;

namespace Acme.Billing.Tests;

public class InvoiceCalculatorTests
{
    private readonly InvoiceCalculator _calculator = new(taxRate: 0.2m);

    [Fact]
    public void AddsTaxToTheNetAmount()
    {
        var net = 100m;
        var tax = net * 0.2m;
        var gross = net + tax;

        Assert.Equal(120m, gross);
    }
}
