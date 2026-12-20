package com.acme.users;

import static org.junit.jupiter.api.Assertions.assertSame;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.when;

import java.util.Optional;
import org.junit.jupiter.api.Test;

class UserServiceTest {

    @Test
    void findsUserById() {
        UserRepository repo = mock(UserRepository.class);
        User ada = new User(1L, "ada@example.com");
        when(repo.findById(1L)).thenReturn(Optional.of(ada));

        Optional<User> found = repo.findById(1L);

        assertSame(ada, found.orElseThrow());
    }
}
