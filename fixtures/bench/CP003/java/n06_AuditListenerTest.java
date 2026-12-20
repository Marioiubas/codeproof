package com.acme.audit;

import static org.mockito.ArgumentMatchers.argThat;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.verify;

import org.junit.jupiter.api.Test;

class AuditListenerTest {

    @Test
    void writesEntryOnUserDeletion() {
        AuditSink sink = mock(AuditSink.class);
        AuditListener listener = new AuditListener(sink);

        listener.onUserDeleted(new UserDeleted("u-9", "admin-1"));

        verify(sink).write(argThat(e -> e.action().equals("USER_DELETED") && e.actor().equals("admin-1")));
    }
}
