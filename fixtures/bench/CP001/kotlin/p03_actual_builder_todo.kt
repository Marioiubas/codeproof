package com.squareup.wire

actual class GrpcRequest

actual open class GrpcRequestBuilder {
  actual open fun url(url: GrpcHttpUrl): GrpcRequestBuilder = TODO("Not yet implemented")
  actual open fun addHeader(
    name: String,
    value: String,
  ): GrpcRequestBuilder = TODO("Not yet implemented")
  actual open fun method(
    method: String,
    body: GrpcRequestBody?,
  ): GrpcRequestBuilder = TODO("Not yet implemented")
  actual open fun build(): GrpcRequest = TODO("Not yet implemented")
}
