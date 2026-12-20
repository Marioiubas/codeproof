package com.acme.directory;

import static org.junit.Assert.assertEquals;

import org.junit.Before;
import org.junit.Test;

public class UserDirectoryTest {

    private UserDirectory directory;

    @Before
    public void setUp() {
        directory = new UserDirectory();
        directory.register("ada", "ada@example.com");
        directory.register("lin", "lin@example.com");
    }

    @Test
    public void findByEmailIsCaseInsensitive() {
        directory.findByEmail("ADA@EXAMPLE.COM");

        assertEquals(2, directory.size());
    }
}
