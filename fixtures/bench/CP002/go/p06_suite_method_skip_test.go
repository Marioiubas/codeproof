package orders

import (
	"testing"

	"github.com/stretchr/testify/suite"
)

type OrderRepoSuite struct {
	suite.Suite
	repo *Repo
}

func (s *OrderRepoSuite) SetupTest() {
	s.repo = NewRepo(NewMemStore())
}

func (s *OrderRepoSuite) TestCancelReleasesReservedStock() {
	s.T().Skip("stock reservation moved to inventory service")
	id := s.repo.Place(Order{SKU: "A1", Qty: 3})
	s.Require().NoError(s.repo.Cancel(id))
	s.Equal(10, s.repo.Stock("A1"))
}

func (s *OrderRepoSuite) TestPlaceAssignsIncreasingIDs() {
	a := s.repo.Place(Order{SKU: "A1", Qty: 1})
	b := s.repo.Place(Order{SKU: "A1", Qty: 1})
	s.Less(a, b)
}

func TestOrderRepoSuite(t *testing.T) {
	suite.Run(t, new(OrderRepoSuite))
}
