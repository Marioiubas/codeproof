using System;
using Acme.Auth;
using NSubstitute;
using NUnit.Framework;

namespace Acme.Auth.Tests
{
    public class AccessTokenTests
    {
        [Test]
        public void ATokenIsExpiredOneSecondAfterItsExpiry()
        {
            var clock = Substitute.For<IClock>();
            clock.UtcNow.Returns(new DateTimeOffset(2026, 1, 1, 0, 0, 1, TimeSpan.Zero));
            var token = new AccessToken("u1", expiresAt: new DateTimeOffset(2026, 1, 1, 0, 0, 0, TimeSpan.Zero), clock);

            Assert.That(token.IsExpired, Is.True);
        }
    }
}
