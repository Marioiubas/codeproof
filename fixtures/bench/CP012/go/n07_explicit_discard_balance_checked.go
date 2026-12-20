package bank

import (
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestWithdrawDebitsBalance(t *testing.T) {
	acct := OpenAccount("acc-9", 500)

	_ = acct.Withdraw(200)

	assert.Equal(t, int64(300), acct.Balance())
	assert.Len(t, acct.Ledger(), 2)
}
