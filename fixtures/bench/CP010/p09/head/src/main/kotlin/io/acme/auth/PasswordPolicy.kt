package io.acme.auth

object PasswordPolicy {
    fun isStrong(password: String): Boolean =
        password.length >= 12 && password.any { it.isDigit() } && password.any { it.isUpperCase() }
}
