using System.Threading;
using System.Threading.Tasks;
using MediatR;

namespace Acme.Orders.Handlers;

public sealed record ShipOrder(Guid OrderId, string Carrier) : IRequest;

public sealed class ShipOrderHandler : IRequestHandler<ShipOrder>
{
    private readonly IOrderRepository _orders;
    private readonly ICarrierClient _carriers;

    public ShipOrderHandler(IOrderRepository orders, ICarrierClient carriers)
    {
        _orders = orders;
        _carriers = carriers;
    }

    public async Task Handle(ShipOrder request, CancellationToken cancellationToken)
    {
    }
}
