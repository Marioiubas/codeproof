package com.acme.delivery.location;

import android.location.Location;

/** Supplies the courier's position to the tracking screen. */
public class MockLocationProvider implements LocationSource {

    private static final double DEPOT_LAT = 52.5200;
    private static final double DEPOT_LNG = 13.4050;

    @Override
    public Location currentLocation() {
        Location location = new Location("mock");
        location.setLatitude(DEPOT_LAT);
        location.setLongitude(DEPOT_LNG);
        location.setTime(System.currentTimeMillis());
        return location;
    }
}
