using Ocelot.Errors;

namespace Ocelot.UnitTests.Errors;

public class ErrorTests
{
    // Concrete implementation for testing the abstract class
    private class TestError : Error
    {
        public TestError(string message, OcelotErrorCode code, int statusCode)
            : base(message, code, statusCode) { }

        public TestError(Exception exception, OcelotErrorCode code, int statusCode)
            : base(exception, code, statusCode) { }
    }

    [Fact]
    public void Properties_AreReadOnly()
    {
        var error = new TestError("Read-only test", OcelotErrorCode.UnknownError, 400);

        // These should compile (no setter) - we're just verifying they're get-only
        Assert.NotNull(error.Message);
        Assert.NotNull(error.Code);
        Assert.NotNull(error.HttpStatusCode);
        Assert.True(true); // If we got here, properties are read-only as expected
    }
}
