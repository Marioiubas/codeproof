package com.acme.auth;

import io.jsonwebtoken.Jwts;
import io.jsonwebtoken.security.Keys;
import java.nio.charset.StandardCharsets;
import java.time.Instant;
import java.util.Date;
import javax.crypto.SecretKey;

public class TokenService {

    private static final SecretKey SIGNING_KEY = Keys.hmacShaKeyFor(
            "hs256-0FAKEbench0java0signing0secret0value0000000000".getBytes(StandardCharsets.UTF_8));

    public String issue(String subject) {
        Instant now = Instant.now();
        return Jwts.builder()
                .subject(subject)
                .issuedAt(Date.from(now))
                .expiration(Date.from(now.plusSeconds(900)))
                .signWith(SIGNING_KEY)
                .compact();
    }
}
