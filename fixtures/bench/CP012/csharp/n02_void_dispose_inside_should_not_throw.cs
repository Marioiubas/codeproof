using NSubstitute;
using Polly.Utils;

namespace Polly.Core.Tests.Utils;

public class DisposeHelperTests
{
    [InlineData(true)]
    [InlineData(false)]
    [Theory]
    public async Task Dispose_DisposeThrows_ExceptionHandled(bool synchronous)
    {
        var disposable = Substitute.For<IAsyncDisposable>();
        disposable.When(async v => await v.DisposeAsync()).Do((_) => throw new InvalidOperationException());

        await Should.NotThrowAsync(async () => await DisposeHelper.TryDisposeSafeAsync(disposable, synchronous));
    }
}
