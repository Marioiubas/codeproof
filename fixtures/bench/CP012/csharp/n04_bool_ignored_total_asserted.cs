using Acme.Cart;
using Xunit;

namespace Acme.Cart.Tests;

public class ShoppingCartTests
{
    [Fact]
    public void AddingAnItemTwiceIncrementsItsQuantity()
    {
        var cart = new ShoppingCart(Catalog.InMemory(("SKU-1", 2.50m)));

        cart.AddItem("SKU-1");
        cart.AddItem("SKU-1");

        Assert.Equal(2, cart.QuantityOf("SKU-1"));
        Assert.Equal(5.00m, cart.Total);
    }
}
