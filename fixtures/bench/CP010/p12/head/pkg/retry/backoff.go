package retry

import "time"

// Delay returns the wait before attempt n (0-based), or false once the budget is spent.
func Delay(n int, base time.Duration, maxAttempts int) (time.Duration, bool) {
	if n >= maxAttempts {
		return 0, false
	}
	return base << uint(n), true
}
