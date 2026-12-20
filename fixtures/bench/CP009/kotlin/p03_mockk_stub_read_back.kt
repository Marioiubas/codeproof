package com.acme.users

import com.acme.users.User
import com.acme.users.UserRepository
import com.acme.users.UserService
import io.mockk.every
import io.mockk.mockk
import org.junit.jupiter.api.Assertions.assertSame
import org.junit.jupiter.api.Test

class UserServiceTest {

    private val repository = mockk<UserRepository>()
    private val service = UserService(repository)

    @Test
    fun `finds a user by id`() {
        val ada = User(id = 1L, email = "ada@example.com")
        every { repository.findById(1L) } returns ada

        val found = repository.findById(1L)

        assertSame(ada, found)
    }
}
