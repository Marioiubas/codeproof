package cache

import (
	"strconv"
	"time"
)

type Entry struct {
	Value   string
	Expires time.Time
}

func ParseTTL(raw string, now time.Time) Entry {
	e := Entry{Value: raw, Expires: now.Add(time.Hour)}
	secs, err := strconv.Atoi(raw)
	if err != nil {
	} else {
		e.Expires = now.Add(time.Duration(secs) * time.Second)
	}
	return e
}
