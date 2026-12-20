package com.acme.media;

import com.azure.storage.blob.BlobContainerClient;
import com.azure.storage.blob.BlobServiceClientBuilder;

public class MediaStore {

    private static final String CONNECTION_STRING =
            "DefaultEndpointsProtocol=https;AccountName=acmemediaprod;"
            + "AccountKey=RkFLRWJlbmNoamF2YWF6dXJlc3RvcmFnZWtleW5vdHJlYWwwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMA==;"
            + "EndpointSuffix=core.windows.net";

    public BlobContainerClient container(String name) {
        return new BlobServiceClientBuilder()
                .connectionString(CONNECTION_STRING)
                .buildClient()
                .getBlobContainerClient(name);
    }
}
