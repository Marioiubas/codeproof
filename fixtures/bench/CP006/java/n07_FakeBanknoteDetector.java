package com.acme.atm.validation;

/**
 * Counterfeit ("fake") banknote detection for the deposit module. Combines the
 * UV and magnetic-ink sensor readings into a rejection decision.
 */
public final class FakeBanknoteDetector {

    private static final double UV_THRESHOLD = 0.62;
    private static final double MAG_THRESHOLD = 0.40;

    public boolean isCounterfeit(SensorReading reading) {
        boolean uvFails = reading.uvFluorescence() > UV_THRESHOLD;
        boolean magFails = reading.magneticInk() < MAG_THRESHOLD;
        return uvFails || magFails;
    }
}
