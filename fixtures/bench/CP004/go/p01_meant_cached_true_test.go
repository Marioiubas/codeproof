package schema

import (
	"reflect"
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestAssociation(t *testing.T) {
	var (
		column       string
		usert        = reflect.TypeOf(User{})
		transactiont = reflect.TypeOf(Transaction{})
		addresst     = reflect.TypeOf(Address{})
	)

	_, cached := associationCache.Load(associationKey{rt: usert, field: "Transactions"})
	assert.False(t, cached)

	_, _, column = InferAssociation(usert, "Transactions")
	assert.Equal(t, "user_id", column)

	_, cached = associationCache.Load(associationKey{rt: usert, field: "Transactions"})
	assert.True(t, true)

	// with cache
	_, _, column = InferAssociation(usert, "Transactions")
	assert.Equal(t, "user_id", column)

	_, _, column = InferAssociation(transactiont, "Buyer")
	assert.Equal(t, "id", column)

	// without struct tags
	_, _, column = InferAssociation(addresst, "User")
	assert.Equal(t, "id", column)

	_, _, column = InferAssociation(usert, "Addresses")
	assert.Equal(t, "user_id", column)
}
