package com.acme.release;

import java.io.IOException;
import org.kohsuke.github.GHRelease;
import org.kohsuke.github.GitHub;
import org.kohsuke.github.GitHubBuilder;

public class ReleasePublisher {

    public GHRelease publish(String tag, String notes) throws IOException {
        GitHub github = new GitHubBuilder()
                .withOAuthToken("ghp_5FAKEbench0java0release0token0000000")
                .build();
        return github.getRepository("acme/widgets")
                .createRelease(tag)
                .body(notes)
                .create();
    }
}
