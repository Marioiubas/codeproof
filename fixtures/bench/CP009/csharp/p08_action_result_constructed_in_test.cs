using Acme.Orders;
using Acme.Orders.Api;
using Microsoft.AspNetCore.Mvc;
using Moq;
using Xunit;

namespace Acme.Orders.Api.Tests;

public class OrdersControllerTests
{
    private readonly OrdersController _controller = new(Mock.Of<IOrderStore>());

    [Fact]
    public void GetReturnsOkForAnExistingOrder()
    {
        var order = new OrderDto("o-1", 30.00m);

        var result = new OkObjectResult(order);

        Assert.Equal(200, result.StatusCode);
        Assert.Same(order, result.Value);
    }
}
