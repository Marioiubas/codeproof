package com.example.notify;

import java.util.concurrent.ExecutorService;

public class NotificationDispatcher {
    private final ExecutorService executor;
    private final SmsClient sms;

    public NotificationDispatcher(ExecutorService executor, SmsClient sms) {
        this.executor = executor;
        this.sms = sms;
    }

    public void sendOneTimeCode(String phone, String code) {
        executor.submit(() -> {
            try {
                sms.send(phone, "Your code is " + code);
            } catch (SmsException e) {}
        });
    }

    public interface SmsClient {
        void send(String phone, String text) throws SmsException;
    }

    public static class SmsException extends Exception {
        public SmsException(String message) {
            super(message);
        }
    }
}
