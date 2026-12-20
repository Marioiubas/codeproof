package com.acme.delivery

import android.app.Application
import com.google.android.libraries.places.api.Places

class DeliveryApp : Application() {
    override fun onCreate() {
        super.onCreate()
        // MAPS_API_KEY is injected by the Gradle secrets plugin from local.properties.
        Places.initializeWithNewPlacesApiEnabled(this, BuildConfig.MAPS_API_KEY)
    }
}

fun serverStripeKey(): String =
    requireNotNull(System.getenv("STRIPE_SECRET_KEY")) { "STRIPE_SECRET_KEY is not set" }
