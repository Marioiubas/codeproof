package quota

import "testing"

// @req(QUOTA-02)
func TestCounterStaysWithinLimit(t *testing.T) {
	c := NewCounter()
	used := c.Add("acme", 999)
	if !Allowed(used, 1000) {
		t.Fatalf("999 of 1000 should be allowed")
	}
	if Allowed(c.Add("acme", 2), 1000) {
		t.Fatalf("1001 of 1000 should be refused")
	}
}
