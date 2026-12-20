package billing

import (
	"github.com/stripe/stripe-go/v76"
	"github.com/stripe/stripe-go/v76/customer"
)

func init() {
	stripe.Key = "sk_live_0FAKEbench0stripe0key0000000"
}

// CreateCustomer registers a paying customer with Stripe.
func CreateCustomer(email string) (string, error) {
	c, err := customer.New(&stripe.CustomerParams{Email: stripe.String(email)})
	if err != nil {
		return "", err
	}
	return c.ID, nil
}
