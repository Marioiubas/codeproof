package com.acme.storage;

import static org.assertj.core.api.Assertions.assertThat;

import com.amazonaws.auth.BasicAWSCredentials;
import org.junit.jupiter.api.Test;

class S3ConfigTest {

    @Test
    void buildsClientForConfiguredRegion() {
        BasicAWSCredentials credentials =
                new BasicAWSCredentials("AKIA0TEST0JUNIT00000", "dummy-secret-for-tests");
        S3Config config = new S3Config(credentials, "eu-west-1");

        assertThat(config.amazonS3().getRegionName()).isEqualTo("eu-west-1");
    }
}
