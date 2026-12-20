using eShop.ClientApp.Models.Basket;
using eShop.ClientApp.Models.Orders;
using eShop.ClientApp.Models.User;

namespace eShop.ClientApp.Services.Order;

public class OrderMockService : IOrderService
{
    private const string MockPaymentToken = "pm_mock_mobile";

    private static readonly OrderCheckout MockOrderCheckout = new()
    {
        PaymentToken = MockPaymentToken,
        City = "FakeCity",
        Country = "FakeCountry",
        ZipCode = "FakeZipCode",
        Street = "FakeStreet"
    };

    private readonly List<Models.Orders.Order> MockOrders = new()
    {
        new Models.Orders.Order
        {
            OrderNumber = 1,
            SequenceNumber = 123,
            OrderDate = DateTime.Now,
            OrderStatus = "Submitted",
            OrderItems = MockOrderItems,
        PaymentToken = MockPaymentToken,
            ShippingCity = MockAdress.City,
            ShippingState = MockAdress.State,
            ShippingCountry = MockAdress.Country,
            ShippingStreet = MockAdress.Street,
            Total = 36.46M
        },
    };

    public async Task<IEnumerable<Models.Orders.Order>> GetOrdersAsync()
    {
        await Task.Delay(10);

        return MockOrders
            .OrderByDescending(o => o.OrderNumber)
            .ToArray();
    }

    public async Task<Models.Orders.Order> GetOrderAsync(int orderId)
    {
        await Task.Delay(10);

        return MockOrders
            .FirstOrDefault(o => o.OrderNumber.Equals(orderId));
    }

}
