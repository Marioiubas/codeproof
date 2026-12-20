package queue

import (
	"context"
	"time"
)

var (
	backoffBegin = 50 * time.Millisecond
	backoffUpper = 2 * time.Second
)

func backoffOptionsDefault(notify <-chan struct{}, end <-chan time.Time) backoffOptions {
	return backoffOptions{begin: backoffBegin, upper: backoffUpper, notify: notify, end: end}
}

func mockBackoffDuration(d time.Duration) func() {
	oldBegin, oldUpper := backoffBegin, backoffUpper
	backoffBegin, backoffUpper = d, d
	return func() {
		backoffBegin, backoffUpper = oldBegin, oldUpper
	}
}
