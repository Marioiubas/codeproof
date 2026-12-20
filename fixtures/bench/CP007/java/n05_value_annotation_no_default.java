package com.acme.billing;

import com.stripe.Stripe;
import jakarta.annotation.PostConstruct;
import org.springframework.beans.factory.annotation.Value;
import org.springframework.stereotype.Component;

@Component
public class StripeInitializer {

    /** Injected from the {@code STRIPE_SECRET_KEY} environment variable via application.yml. */
    @Value("${stripe.secret-key}")
    private String secretKey;

    @PostConstruct
    void init() {
        if (!secretKey.startsWith("sk_")) {
            throw new IllegalStateException("stripe.secret-key does not look like a secret key");
        }
        Stripe.apiKey = secretKey;
    }
}
