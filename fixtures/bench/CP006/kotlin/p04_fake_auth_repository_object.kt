package com.acme.wallet.auth

import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

interface AuthRepository {
    val session: StateFlow<Session?>
    suspend fun signIn(email: String, password: String): Result<Session>
}

data class Session(val userId: String, val token: String)

object FakeAuthRepository : AuthRepository {
    private val _session = MutableStateFlow<Session?>(null)
    override val session: StateFlow<Session?> = _session

    override suspend fun signIn(email: String, password: String): Result<Session> {
        delay(300)
        val s = Session(userId = email.substringBefore('@'), token = "fake-token")
        _session.value = s
        return Result.success(s)
    }
}

object AppGraph {
    val authRepository: AuthRepository = FakeAuthRepository
}
