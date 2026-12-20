package com.acme.delivery

import android.app.Application
import com.google.android.libraries.places.api.Places

class DeliveryApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Places.initializeWithNewPlacesApiEnabled(this, "AIzaSyFAKEbench0kotlin0places0key0000")
    }
}
