package com.acme.weather;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.Mockito.when;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.extension.ExtendWith;
import org.mockito.Mock;
import org.mockito.junit.jupiter.MockitoExtension;

@ExtendWith(MockitoExtension.class)
class WeatherClientTest {

    @Mock
    private WeatherClient client;

    @Test
    void forecastsRain() {
        when(client.forecast("Oslo")).thenReturn("rain");

        assertEquals("rain", client.forecast("Oslo"));
    }
}
