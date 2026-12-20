package com.example.io;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;

import java.io.ByteArrayInputStream;
import java.io.InputStream;
import org.junit.jupiter.api.Test;

class FramedInputStreamTest {

    @Test
    void skipJumpsOverHeaderBytes() throws Exception {
        byte[] data = {0x7f, 'F', 'R', 1, 2, 3};
        try (InputStream in = new FramedInputStream(new ByteArrayInputStream(data))) {
            assertEquals(3, in.skip(3));
            assertArrayEquals(new byte[] {1, 2, 3}, in.readAllBytes());
        }
    }

    @Test
    void skipPastEndReturnsRemainingCount() throws Exception {
        try (InputStream in = new FramedInputStream(new ByteArrayInputStream(new byte[] {9, 9}))) {
            assertEquals(2, in.skip(10));
            assertEquals(-1, in.read());
        }
    }
}
