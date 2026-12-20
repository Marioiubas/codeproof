package password

import "unicode/utf8"

const CurrentCost = 10

// LongEnough reports whether pw has at least min runes.
func LongEnough(pw string, min int) bool {
	return utf8.RuneCountInString(pw) >= min
}

// NeedsRehash reports whether a stored hash with cost should be upgraded.
func NeedsRehash(cost int) bool {
	return cost < CurrentCost
}
