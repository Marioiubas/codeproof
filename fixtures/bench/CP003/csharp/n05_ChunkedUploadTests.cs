using Xunit;

namespace Storage.Uploads.Tests;

public class ChunkedUploadTests
{
    [Fact]
    public async Task RejectsChunkBeyondDeclaredLength()
    {
        var upload = new ChunkedUpload(declaredLength: 1024);
        await upload.AppendAsync(new byte[1000]);

        await Assert.ThrowsAsync<UploadOverflowException>(() => upload.AppendAsync(new byte[100]));
    }
}
