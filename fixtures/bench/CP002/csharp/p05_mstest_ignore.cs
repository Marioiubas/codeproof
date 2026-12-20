using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Shipping.Tests;

[TestClass]
public class RateCardTests
{
    [TestMethod]
    public void DomesticParcelUsesBaseRate()
    {
        var card = RateCard.Load("2024-domestic");
        Assert.AreEqual(5.40m, card.Quote(weightKg: 1.0m, zone: 1));
    }

    [TestMethod]
    [Ignore("carrier changed surcharge table; waiting for new fixture")]
    public void RemoteZoneAddsSurcharge()
    {
        var card = RateCard.Load("2024-domestic");
        Assert.AreEqual(9.90m, card.Quote(weightKg: 1.0m, zone: 8));
    }
}
