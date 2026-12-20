package com.acme.notifications.config;

import org.springframework.context.annotation.Bean;
import org.springframework.context.annotation.Configuration;
import org.springframework.context.annotation.Profile;
import org.springframework.mail.MailSender;
import org.springframework.mail.SimpleMailMessage;

@Configuration
public class MailConfig {

    @Bean
    @Profile("!prod")
    public MailSender mockMailSender() {
        return new MailSender() {
            @Override
            public void send(SimpleMailMessage message) {
                System.out.println("[mail] to=" + String.join(",", message.getTo()));
            }

            @Override
            public void send(SimpleMailMessage... messages) {
                for (SimpleMailMessage m : messages) {
                    send(m);
                }
            }
        };
    }
}
