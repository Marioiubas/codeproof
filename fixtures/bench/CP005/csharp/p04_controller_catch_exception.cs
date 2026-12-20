using System;
using Microsoft.AspNetCore.Mvc;

namespace Shop.Api.Controllers;

[ApiController]
[Route("api/orders")]
public class OrdersController : ControllerBase
{
    private readonly IOrderService _orders;

    public OrdersController(IOrderService orders) => _orders = orders;

    [HttpPost("{id}/cancel")]
    public IActionResult Cancel(Guid id)
    {
        try
        {
            _orders.Cancel(id);
        }
        catch (Exception)
        {
        }

        return NoContent();
    }
}

public interface IOrderService
{
    void Cancel(Guid id);
}
