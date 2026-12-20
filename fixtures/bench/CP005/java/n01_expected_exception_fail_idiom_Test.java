package org.apache.commons.lang3.util;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.fail;

import org.junit.jupiter.api.Test;

class FluentBitSetTest {

    private FluentBitSet newInstance(final int nbits) {
        return new FluentBitSet(nbits);
    }

    /**
     * Tests {@link FluentBitSet#nextSetBit(int)}.
     */
    @Test
    void test_nextSetBitI() {
        // Test for method int java.util.BitSet.nextSetBit()
        final FluentBitSet bs = newInstance(500);
        bs.set(5);
        bs.set(32);
        bs.set(63);
        bs.set(64);
        bs.set(71, 110);
        bs.set(127, 130);
        bs.set(193);
        bs.set(450);
        try {
            bs.nextSetBit(-1);
            fail("Expected IndexOutOfBoundsException for negative index");
        } catch (final IndexOutOfBoundsException e) {
            // correct behavior
        }
        assertEquals(5, bs.nextSetBit(0), "nextSetBit() returned the wrong value");
        assertEquals(5, bs.nextSetBit(5), "nextSetBit() returned the wrong value");
        assertEquals(32, bs.nextSetBit(6), "nextSetBit() returned the wrong value");
        assertEquals(32, bs.nextSetBit(32), "nextSetBit() returned the wrong value");
        assertEquals(63, bs.nextSetBit(33), "nextSetBit() returned the wrong value");

        // boundary tests
        assertEquals(63, bs.nextSetBit(63), "nextSetBit() returned the wrong value");
        assertEquals(64, bs.nextSetBit(64), "nextSetBit() returned the wrong value");

        // at bitset element 1
        assertEquals(71, bs.nextSetBit(65), "nextSetBit() returned the wrong value");
        assertEquals(71, bs.nextSetBit(71), "nextSetBit() returned the wrong value");
        assertEquals(72, bs.nextSetBit(72), "nextSetBit() returned the wrong value");
        assertEquals(127, bs.nextSetBit(110), "nextSetBit() returned the wrong value");

        // boundary tests
        assertEquals(127, bs.nextSetBit(127), "nextSetBit() returned the wrong value");
        assertEquals(128, bs.nextSetBit(128), "nextSetBit() returned the wrong value");

        // at bitset element 2
        assertEquals(193, bs.nextSetBit(130), "nextSetBit() returned the wrong value");

        assertEquals(193, bs.nextSetBit(191), "nextSetBit() returned the wrong value");
        assertEquals(193, bs.nextSetBit(192), "nextSetBit() returned the wrong value");
        assertEquals(193, bs.nextSetBit(193), "nextSetBit() returned the wrong value");
        assertEquals(450, bs.nextSetBit(194), "nextSetBit() returned the wrong value");
        assertEquals(450, bs.nextSetBit(255), "nextSetBit() returned the wrong value");
        assertEquals(450, bs.nextSetBit(256), "nextSetBit() returned the wrong value");
        assertEquals(450, bs.nextSetBit(450), "nextSetBit() returned the wrong value");

        assertEquals(-1, bs.nextSetBit(451), "nextSetBit() returned the wrong value");
        assertEquals(-1, bs.nextSetBit(511), "nextSetBit() returned the wrong value");
        assertEquals(-1, bs.nextSetBit(512), "nextSetBit() returned the wrong value");
        assertEquals(-1, bs.nextSetBit(800), "nextSetBit() returned the wrong value");
    }
}
