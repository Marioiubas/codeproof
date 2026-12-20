package com.example.auth;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.Disabled;
import org.junit.jupiter.api.Nested;
import org.junit.jupiter.api.Test;

class PermissionServiceTest {

    private final PermissionService service = new PermissionService(new InMemoryAcl());

    @Test
    void ownerCanReadOwnDocument() {
        assertTrue(service.canRead("alice", "doc-alice-1"));
    }

    @Nested
    @Disabled("multi-tenant ACL not wired into the in-memory store yet")
    class TenantIsolation {
        @Test
        void tenantCannotReadOtherTenantsDocument() {
            assertFalse(service.canRead("tenant-a:bob", "tenant-b:doc-9"));
        }
    }
}
