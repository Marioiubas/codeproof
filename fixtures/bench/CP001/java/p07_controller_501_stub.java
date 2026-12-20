package com.acme.web;

import org.springframework.http.HttpStatus;
import org.springframework.http.ResponseEntity;
import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api/accounts")
public class AccountController {
    private final AccountRepository accounts;

    public AccountController(AccountRepository accounts) {
        this.accounts = accounts;
    }

    @GetMapping("/{id}")
    public ResponseEntity<Account> get(@PathVariable long id) {
        return accounts.findById(id).map(ResponseEntity::ok).orElse(ResponseEntity.notFound().build());
    }

    @PostMapping("/{id}/close")
    public ResponseEntity<Void> close(@PathVariable long id) {
        // TODO implement account closure workflow
        return ResponseEntity.status(HttpStatus.NOT_IMPLEMENTED).build();
    }
}
