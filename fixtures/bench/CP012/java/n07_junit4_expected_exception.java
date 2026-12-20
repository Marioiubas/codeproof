package com.acme.bank;

import org.junit.Test;

public class AccountTest {

    @Test(expected = IllegalStateException.class)
    public void withdrawingFromClosedAccountFails() {
        Account account = new Account("acc-1", 100);
        account.close();

        account.withdraw(10);
    }
}
