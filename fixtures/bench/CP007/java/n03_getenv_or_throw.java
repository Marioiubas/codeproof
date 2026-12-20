package com.acme.release;

import java.util.Optional;

public final class Credentials {

    private Credentials() {}

    public static String githubToken() {
        return Optional.ofNullable(System.getenv("GITHUB_TOKEN"))
                .filter(token -> !token.isBlank())
                .orElseThrow(() -> new IllegalStateException("GITHUB_TOKEN is not set"));
    }

    public static String awsSecretAccessKey() {
        return Optional.ofNullable(System.getenv("AWS_SECRET_ACCESS_KEY"))
                .orElseThrow(() -> new IllegalStateException("AWS_SECRET_ACCESS_KEY is not set"));
    }
}
