using Azure.Storage.Blobs;

namespace Acme.Exports;

public class ExportStore
{
    private readonly BlobContainerClient _container = new(
        "DefaultEndpointsProtocol=https;AccountName=acmeexports;AccountKey=RkFLRWJlbmNoY3NoYXJwYXp1cmVzdG9yYWdla2V5bm90cmVhbDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMA==;EndpointSuffix=core.windows.net",
        "exports");

    public async Task<Uri> SaveAsync(string name, Stream content)
    {
        var blob = _container.GetBlobClient(name);
        await blob.UploadAsync(content, overwrite: true);
        return blob.Uri;
    }
}
