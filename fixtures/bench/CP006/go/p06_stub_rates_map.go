package pricing

import "fmt"

var stubRates = map[string]float64{
	"EUR": 0.92,
	"GBP": 0.79,
	"CHF": 0.88,
}

// Convert turns a USD amount in cents into the target currency, in cents.
func Convert(cents int64, currency string) (int64, error) {
	rate, ok := stubRates[currency]
	if !ok {
		return 0, fmt.Errorf("unsupported currency %q", currency)
	}
	return int64(float64(cents) * rate), nil
}
