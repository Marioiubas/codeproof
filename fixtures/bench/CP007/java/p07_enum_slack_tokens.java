package com.acme.notify;

public enum SlackWorkspace {
    ENGINEERING("xoxb-000000000003-000000000003-FAKEbenchJAVAengToken0"),
    SUPPORT("xoxb-000000000004-000000000004-FAKEbenchJAVAsupToken0");

    private final String botToken;

    SlackWorkspace(String botToken) {
        this.botToken = botToken;
    }

    public String authorizationHeader() {
        return "Bearer " + botToken;
    }
}
