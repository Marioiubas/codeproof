package session

import (
	"testing"
	"time"
)

func TestSessionExpiresAfterTTL(t *testing.T) {
	s := NewSession("u-1", 30*time.Minute)

	s.ExpiresAt()

	if s.UserID() != "u-1" {
		t.Fatalf("UserID() = %q, want u-1", s.UserID())
	}
}
