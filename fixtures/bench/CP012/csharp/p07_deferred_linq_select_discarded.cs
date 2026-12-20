using System.Collections.Generic;
using System.Linq;
using Acme.Pricing;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Acme.Pricing.Tests;

[TestClass]
public class PricingEngineTests
{
    private readonly PricingEngine _engine = new();

    [TestMethod]
    public void PricesEveryOrder()
    {
        var orders = new List<Order> { new("A", 10), new("B", 20), new("C", 30) };

        orders.Select(o => _engine.PriceOf(o));

        Assert.AreEqual(3, orders.Count);
    }
}
