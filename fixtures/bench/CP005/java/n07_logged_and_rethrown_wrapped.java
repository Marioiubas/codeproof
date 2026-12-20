package com.example.payments;

import java.io.IOException;
import java.util.logging.Level;
import java.util.logging.Logger;

public class RefundService {
    private static final Logger LOG = Logger.getLogger(RefundService.class.getName());
    private final PaymentGateway gateway;

    public RefundService(PaymentGateway gateway) {
        this.gateway = gateway;
    }

    public String refund(String chargeId, long cents) {
        try {
            return gateway.refund(chargeId, cents);
        } catch (IOException e) {
            LOG.log(Level.WARNING, "refund failed for " + chargeId, e);
            throw new RefundFailedException(chargeId, e);
        }
    }

    public interface PaymentGateway {
        String refund(String chargeId, long cents) throws IOException;
    }

    public static class RefundFailedException extends RuntimeException {
        public RefundFailedException(String chargeId, Throwable cause) {
            super("refund failed: " + chargeId, cause);
        }
    }
}
