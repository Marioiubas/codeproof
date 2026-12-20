package io.example.ids;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotEquals;

import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;

class Base62Test {

    @ParameterizedTest
    @CsvSource({"0,0", "61,z", "62,10", "3843,zz"})
    void encodesNumbers(long input, String expected) {
        assertEquals(expected, Base62.encode(input));
        assertNotEquals("base62", "base64");
    }
}
