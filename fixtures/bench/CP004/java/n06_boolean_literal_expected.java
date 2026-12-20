package com.example.flags;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.Test;

class RolloutTest {

    @Test
    void zeroPercentRolloutIsOffForEveryone() {
        Rollout rollout = Rollout.percent(0);
        assertFalse(rollout.isOnFor("user-1"));
        assertEquals(false, rollout.isOnFor("user-2"));
        assertTrue(!rollout.isOnFor("user-3"));
    }
}
