package com.alibaba.cobar.route.util;

import java.util.Set;

import junit.framework.Assert;

import org.junit.Test;

/**
 * @author <a href="mailto:shuo.qius@alibaba-inc.com">QIU Shuo</a>
 */
public class PermutationUtilTest {

    @Test
    public void testPermutateNull() {
        try {
            PermutationUtil.permutateSQL("-");
            Assert.assertFalse(true);
        } catch (IllegalArgumentException e) {
            Assert.assertTrue(true);
        } catch (Throwable t) {
            Assert.assertFalse(true);
        }
    }

}
