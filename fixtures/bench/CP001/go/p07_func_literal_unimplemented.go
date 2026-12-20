package validate

import (
	"fmt"
	"net/mail"
)

type Rule struct {
	Name  string
	Check func(string) error
}

var Rules = []Rule{
	{
		Name: "email",
		Check: func(v string) error {
			if _, err := mail.ParseAddress(v); err != nil {
				return fmt.Errorf("invalid email %q: %w", v, err)
			}
			return nil
		},
	},
	{
		Name: "phone",
		Check: func(v string) error {
			panic("unimplemented")
		},
	},
}
