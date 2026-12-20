package com.example.users

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull

class UserRepositoryTest {
    private val repo = UserRepository(InMemoryDb())

    @Test
    fun findsInsertedUserByEmail() {
        repo.insert(User(id = 7, email = "ada@example.com", name = "Ada"))

        val user = assertNotNull(repo.findByEmail("ada@example.com"))
        assertEquals(7, user.id)
        assertEquals("Ada", user.name)
    }
}
