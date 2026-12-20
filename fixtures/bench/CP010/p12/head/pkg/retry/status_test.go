package retry

import "testing"

// @req(NET-03)
func TestRetryableStatuses(t *testing.T) {
	cases := map[int]bool{429: true, 503: true, 404: false, 500: false}
	for status, want := range cases {
		if got := Retryable(status); got != want {
			t.Errorf("Retryable(%d) = %v, want %v", status, got, want)
		}
	}
}
