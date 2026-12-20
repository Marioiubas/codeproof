using Microsoft.Extensions.DependencyInjection;

namespace Contoso.Checkout;

public interface ITaxCalculator
{
    decimal TaxFor(decimal subtotal, string postalCode);
}

internal sealed class FakeTaxCalculator : ITaxCalculator
{
    public decimal TaxFor(decimal subtotal, string postalCode) => 0m;
}

public static class CheckoutServiceCollectionExtensions
{
    public static IServiceCollection AddCheckout(this IServiceCollection services)
    {
        services.AddScoped<ITaxCalculator, FakeTaxCalculator>();
        services.AddScoped<CheckoutService>();
        return services;
    }
}
