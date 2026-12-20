package notify

import "testing"

type recordingSender struct {
	sent []string
}

func (r *recordingSender) Send(to, body string) error {
	r.sent = append(r.sent, to)
	return nil
}

func (r *recordingSender) Close() {}

func TestNotifierSendsOncePerRecipient(t *testing.T) {
	s := &recordingSender{}
	n := New(s)
	n.Broadcast([]string{"a@example.com", "a@example.com", "b@example.com"}, "hi")
	if len(s.sent) != 2 {
		t.Fatalf("sent %d messages, want 2", len(s.sent))
	}
}
