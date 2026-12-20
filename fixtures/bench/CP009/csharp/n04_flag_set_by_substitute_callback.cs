using NSubstitute;
using Polly.Utils;

namespace Polly.Core.Tests.Utils;

public class DisposeHelperTests
{
    [InlineData(true)]
    [InlineData(false)]
    [Theory]
    public async Task Dispose_AsyncDisposable_Ok(bool synchronous)
    {
        var disposable = Substitute.For<IAsyncDisposable>();
        bool disposed = false;

        disposable.When(async (p) => await p.DisposeAsync())
                  .Do((_) => disposed = true);

        await DisposeHelper.TryDisposeSafeAsync(disposable, synchronous);

        disposed.ShouldBeTrue();
    }
}
