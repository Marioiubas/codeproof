using System;
using Microsoft.Extensions.Logging;

namespace Shop.Payments;

public class RefundProcessor
{
    private readonly IPaymentGateway _gateway;
    private readonly ILogger<RefundProcessor> _logger;

    public RefundProcessor(IPaymentGateway gateway, ILogger<RefundProcessor> logger)
    {
        _gateway = gateway;
        _logger = logger;
    }

    public string Refund(string chargeId, decimal amount)
    {
        try
        {
            return _gateway.Refund(chargeId, amount);
        }
        catch (Exception ex)
        {
            _logger.LogError(ex, "Refund of {Amount} for {ChargeId} failed", amount, chargeId);
            throw;
        }
    }
}

public interface IPaymentGateway
{
    string Refund(string chargeId, decimal amount);
}
