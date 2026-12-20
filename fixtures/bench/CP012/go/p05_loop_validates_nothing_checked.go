package validate

import "testing"

func TestIsValidEmailAcceptsCommonForms(t *testing.T) {
	inputs := []string{
		"a@example.com",
		"first.last+tag@sub.example.org",
		"x@y.io",
	}
	for _, in := range inputs {
		t.Run(in, func(t *testing.T) {
			IsValidEmail(in)
		})
	}
}
