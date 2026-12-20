package com.example.users;

import static org.assertj.core.api.Assertions.assertThat;

import java.util.Optional;
import org.junit.jupiter.api.Test;

class UserDirectoryTest {

    private final UserDirectory directory = UserDirectory.withUsers("ada@example.com", "grace@example.com");

    @Test
    void findsUserByEmailCaseInsensitively() {
        Optional<String> found = directory.findEmail("ADA@Example.com");
        assertThat(found).isPresent();
        assertThat(found).contains("ada@example.com");
    }
}
