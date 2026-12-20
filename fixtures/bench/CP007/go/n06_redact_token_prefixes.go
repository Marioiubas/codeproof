package logging

import "strings"

var secretPrefixes = []string{"AKIA", "ghp_", "gho_", "sk-", "xoxb-"}

// Redact masks anything that looks like a credential before it reaches the
// log sink, keeping only the prefix so operators can tell what leaked.
func Redact(field string) string {
	for _, p := range secretPrefixes {
		if strings.HasPrefix(field, p) && len(field) > len(p)+4 {
			return p + strings.Repeat("*", len(field)-len(p))
		}
	}
	return field
}
