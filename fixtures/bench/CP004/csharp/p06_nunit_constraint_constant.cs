using NUnit.Framework;

namespace Contoso.Inventory.Tests
{
    [TestFixture]
    public class StockLevelTests
    {
        [Test]
        public void ReorderIsTriggeredBelowThreshold()
        {
            var stock = new StockLevel(sku: "A-100", onHand: 3, reorderAt: 5);

            Assert.That(stock.NeedsReorder, Is.True);
            Assert.That(true, Is.True, "reorder flag evaluated");
        }
    }
}
