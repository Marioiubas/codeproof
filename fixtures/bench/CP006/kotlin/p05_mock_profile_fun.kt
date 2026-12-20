package com.acme.social.profile

import androidx.lifecycle.ViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

data class Profile(val handle: String, val displayName: String, val followers: Int)

fun mockProfile(handle: String): Profile =
    Profile(handle = handle, displayName = handle.replaceFirstChar { it.uppercase() }, followers = 1_204)

class ProfileViewModel(handle: String) : ViewModel() {
    private val _profile = MutableStateFlow(mockProfile(handle))
    val profile = _profile.asStateFlow()

    fun follow() {
        _profile.value = _profile.value.copy(followers = _profile.value.followers + 1)
    }
}
