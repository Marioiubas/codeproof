package auth

import "testing"

// @req(POLY-02)
func TestVerifyToken(t *testing.T) {
	if VerifyToken("short") {
		t.Fatal("expected short token to fail")
	}
}

func TestSkippedAudit(t *testing.T) {
	t.Skip("not ready yet")
}
