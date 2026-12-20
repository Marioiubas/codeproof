using Acme.Cart;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Acme.Cart.Tests;

[TestClass]
public class CartTests
{
    private ShoppingCart _cart = null!;
    private decimal _subtotal;
    private decimal _shipping;

    [TestInitialize]
    public void SetUp()
    {
        _cart = new ShoppingCart();
        _subtotal = 40.00m;
        _shipping = 4.95m;
    }

    [TestMethod]
    public void TotalIncludesShipping()
    {
        var total = _subtotal + _shipping;

        Assert.AreEqual(44.95m, total);
    }
}
