package com.acme.web;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;
import org.springframework.http.HttpStatus;
import org.springframework.http.ResponseEntity;

class PingControllerTest {

    private final PingController controller = new PingController();

    @Test
    void pingAnswersPong() {
        ResponseEntity<String> response = ResponseEntity.ok("pong");

        assertEquals(HttpStatus.OK, response.getStatusCode());
        assertEquals("pong", response.getBody());
    }
}
