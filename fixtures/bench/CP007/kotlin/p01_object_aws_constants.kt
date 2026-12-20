package com.acme.sync

import aws.sdk.kotlin.runtime.auth.credentials.StaticCredentialsProvider
import aws.sdk.kotlin.services.s3.S3Client

object SyncCredentials {
    const val ACCESS_KEY_ID = "AKIA8FAKE0BENCH0KTLN"
    const val SECRET_ACCESS_KEY = "Kb3nchF4keK0tl1nS3cr3tAcc3ssK3y000000000"
}

suspend fun <T> withSyncBucket(block: suspend (S3Client) -> T): T =
    S3Client.fromEnvironment {
        region = "eu-north-1"
        credentialsProvider = StaticCredentialsProvider {
            accessKeyId = SyncCredentials.ACCESS_KEY_ID
            secretAccessKey = SyncCredentials.SECRET_ACCESS_KEY
        }
    }.use { block(it) }
