package billing

import (
	"context"
	"fmt"
)

type Gateway interface {
	Charge(ctx context.Context, customerID string, cents int64) (string, error)
}

func ChargeInvoice(ctx context.Context, gw Gateway, customerID string, cents int64) (string, error) {
	receipt, err := gw.Charge(ctx, customerID, cents)
	if err != nil {
		return "", fmt.Errorf("charge customer %s: %w", customerID, err)
	}
	return receipt, nil
}
