using System;
using System.IO;

namespace Acme.Storage;

public sealed class AzureBlobStore : IBlobStore
{
    private readonly string _container;

    public AzureBlobStore(string container) => _container = container;

    public Stream OpenRead(string key) => throw new NotSupportedException("Not implemented yet");

    public void Write(string key, Stream content) => throw new NotSupportedException("Not implemented yet");

    public string Describe() => $"azure://{_container}";
}
