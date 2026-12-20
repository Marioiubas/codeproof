using System.ComponentModel.DataAnnotations;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Configuration;

namespace Acme.Billing;

public sealed class StripeOptions
{
    public const string Section = "Stripe";

    /// <summary>Secret key, e.g. <c>sk_live_...</c>; supplied by user-secrets or Key Vault.</summary>
    [Required, RegularExpression("^sk_(live|test)_[A-Za-z0-9]+$")]
    public string SecretKey { get; init; } = string.Empty;
}

public static class StripeRegistration
{
    public static IServiceCollection AddStripe(this IServiceCollection services, IConfiguration config)
    {
        services.AddOptions<StripeOptions>()
            .Bind(config.GetSection(StripeOptions.Section))
            .ValidateDataAnnotations()
            .ValidateOnStart();
        return services;
    }
}
