package com.acme.llm;

import java.io.IOException;
import okhttp3.Interceptor;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;

public final class LlmHttp {

    private static final class AuthInterceptor implements Interceptor {
        @Override
        public Response intercept(Chain chain) throws IOException {
            Request request = chain.request().newBuilder()
                    .header("Authorization", "Bearer sk-5bench5FAKE5java5interceptor5value55555555555555")
                    .build();
            return chain.proceed(request);
        }
    }

    public static OkHttpClient client() {
        return new OkHttpClient.Builder().addInterceptor(new AuthInterceptor()).build();
    }
}
