package retry

// Retryable reports whether an HTTP status should be retried.
func Retryable(status int) bool {
	switch status {
	case 429, 502, 503, 504:
		return true
	default:
		return false
	}
}
