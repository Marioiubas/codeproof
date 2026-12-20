using Stripe;

var builder = WebApplication.CreateBuilder(args);
StripeConfiguration.ApiKey = "sk_live_0FAKEbench0csharp0program000";

var app = builder.Build();

app.MapPost("/refunds/{paymentIntent}", async (string paymentIntent) =>
{
    var refund = await new RefundService().CreateAsync(new RefundCreateOptions { PaymentIntent = paymentIntent });
    return Results.Ok(new { refund.Id, refund.Status });
});

app.Run();
