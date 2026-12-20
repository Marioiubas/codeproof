package com.example.time;

import static org.assertj.core.api.Assertions.assertThat;

import org.junit.jupiter.api.Test;

class MonotonicClockTest {

    private final MonotonicClock clock = new MonotonicClock();

    @Test
    void readingsAdvance() throws InterruptedException {
        long first = clock.nanos();
        Thread.sleep(1);
        assertThat(clock.nanos()).isGreaterThan(first);
        assertThat(clock.tick()).isNotEqualTo(clock.tick());
    }
}
