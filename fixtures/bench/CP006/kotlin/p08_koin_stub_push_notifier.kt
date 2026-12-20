package com.acme.chat.di

import android.util.Log
import org.koin.dsl.module

interface Notifier {
    suspend fun notify(userId: String, title: String, body: String)
}

class StubPushNotifier : Notifier {
    override suspend fun notify(userId: String, title: String, body: String) {
        Log.d("Push", "would push to $userId: $title")
    }
}

val appModule = module {
    single<Notifier> { StubPushNotifier() }
}
