using System.Security.Claims;
using Microsoft.AspNetCore.Http;

namespace Contoso.Portal.Security;

public sealed class FakeIdentityMiddleware
{
    private readonly RequestDelegate _next;

    public FakeIdentityMiddleware(RequestDelegate next) => _next = next;

    public Task InvokeAsync(HttpContext context)
    {
        var identity = new ClaimsIdentity(
            new[]
            {
                new Claim(ClaimTypes.NameIdentifier, "00000000-0000-0000-0000-000000000001"),
                new Claim(ClaimTypes.Role, "Administrator"),
            },
            authenticationType: "Fake");
        context.User = new ClaimsPrincipal(identity);
        return _next(context);
    }
}
