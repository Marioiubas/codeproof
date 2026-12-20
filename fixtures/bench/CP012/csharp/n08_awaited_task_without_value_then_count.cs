using System.Threading.Tasks;
using Acme.Orders;
using Acme.Orders.Persistence;
using Microsoft.EntityFrameworkCore;
using Xunit;

namespace Acme.Orders.Tests;

public class OrderRepositoryTests
{
    [Fact]
    public async Task SavePersistsTheOrder()
    {
        var options = new DbContextOptionsBuilder<ShopContext>().UseInMemoryDatabase("save-order").Options;
        await using var db = new ShopContext(options);
        var repository = new OrderRepository(db);

        await repository.SaveAsync(new Order("o-1", 30m));

        Assert.Equal(1, await db.Orders.CountAsync());
        Assert.Equal(30m, (await db.Orders.SingleAsync()).Total);
    }
}
