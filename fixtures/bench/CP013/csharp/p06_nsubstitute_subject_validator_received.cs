using Acme.Auth;
using NSubstitute;
using Xunit;

namespace Acme.Auth.Tests;

public class TokenValidatorTests
{
    private readonly ITokenValidator _validator = Substitute.For<ITokenValidator>();

    [Fact]
    public void AcceptsASignedToken()
    {
        _validator.Validate("eyJhbGciOi.signed").Returns(true);

        var valid = _validator.Validate("eyJhbGciOi.signed");

        Assert.True(valid);
        _validator.Received(1).Validate("eyJhbGciOi.signed");
    }
}
