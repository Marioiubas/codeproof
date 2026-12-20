package orders_test

import (
	"testing"

	"github.com/stretchr/testify/suite"

	"example.com/shop/orders"
)

type CheckoutSuite struct {
	suite.Suite
	svc *orders.Service
}

func (s *CheckoutSuite) SetupTest() {
	s.svc = orders.NewService(orders.NewMemoryStore())
}

func (s *CheckoutSuite) TestCheckoutCreatesOrder() {
	cart := orders.Cart{Items: []orders.Item{{SKU: "BX-1", Qty: 2}}}
	order, err := s.svc.Checkout(cart)
	s.Require().NoError(err)
	s.NotNil(order)
	s.NotEmpty(order.ID)
}

func TestCheckoutSuite(t *testing.T) {
	suite.Run(t, new(CheckoutSuite))
}
