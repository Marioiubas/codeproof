package fraud

import "time"

// Flagged reports whether more than max charges fall inside window before now.
func Flagged(charges []time.Time, now time.Time, window time.Duration, max int) bool {
	count := 0
	for _, at := range charges {
		if now.Sub(at) <= window {
			count++
		}
	}
	return count > max
}
