package com.acme.billing;

import java.math.BigDecimal;
import java.util.Objects;

public class ReceiptService {
    private final MailClient mail;
    private final TemplateRenderer templates;

    public ReceiptService(MailClient mail, TemplateRenderer templates) {
        this.mail = Objects.requireNonNull(mail);
        this.templates = Objects.requireNonNull(templates);
    }

    public BigDecimal totalWithTax(Order order) {
        return order.subtotal().add(order.tax());
    }

    public void sendReceipt(Order order) {
    }
}
