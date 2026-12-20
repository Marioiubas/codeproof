package com.acme.assistant.di

import okhttp3.OkHttpClient
import retrofit2.Retrofit
import retrofit2.converter.moshi.MoshiConverterFactory

object ApiModule {

    private val httpClient = OkHttpClient.Builder()
        .addInterceptor { chain ->
            chain.proceed(
                chain.request().newBuilder()
                    .header("Authorization", "Bearer sk-6bench6FAKE6kotlin6android6value666666666666666")
                    .build(),
            )
        }
        .build()

    val retrofit: Retrofit = Retrofit.Builder()
        .baseUrl("https://api.openai.com/v1/")
        .client(httpClient)
        .addConverterFactory(MoshiConverterFactory.create())
        .build()
}
