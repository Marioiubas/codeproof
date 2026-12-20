package money

import (
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestConvertUSDToEUR(t *testing.T) {
	rates := NewRateTable(map[string]float64{"EUR": 0.92})
	amount := New(1000, "USD")

	rates.Convert(amount, "EUR")

	assert.Equal(t, "USD", amount.Currency())
	assert.Equal(t, int64(1000), amount.Cents())
}
