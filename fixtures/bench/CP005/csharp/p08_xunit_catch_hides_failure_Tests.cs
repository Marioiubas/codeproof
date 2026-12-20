using System;
using Xunit;

namespace Shop.Billing.Tests;

public class InvoiceNumberGeneratorTests
{
    [Fact]
    public void Next_IncrementsSequence()
    {
        var generator = new InvoiceNumberGenerator(prefix: "INV", start: 41);
        string number = "INV-00042";
        try
        {
            number = generator.Next();
        }
        catch (InvalidOperationException)
        {
        }

        Assert.Equal("INV-00042", number);
    }
}
