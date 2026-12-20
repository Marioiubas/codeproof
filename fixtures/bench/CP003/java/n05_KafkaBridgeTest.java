package com.acme.bridge;

import org.junit.jupiter.api.Disabled;
import org.junit.jupiter.api.Test;

class KafkaBridgeTest {

    @Disabled("needs embedded broker; re-enable after JIRA-881")
    @Test
    void forwardsMessagesToTopic() {
        KafkaBridge bridge = KafkaBridge.connect("localhost:9092");
        bridge.forward("orders", "{\"id\":1}");
        bridge.close();
    }
}
