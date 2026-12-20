package quota

import "testing"

// @req(QUOTA-02)
func TestCounterAccumulatesPerTenant(t *testing.T) {
	c := NewCounter()
	c.Add("acme", 3)
	if got := c.Add("acme", 4); got != 7 {
		t.Fatalf("Add = %d, want 7", got)
	}
	if got := c.Add("globex", 1); got != 1 {
		t.Fatalf("other tenant = %d, want 1", got)
	}
}
