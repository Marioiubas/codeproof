package orders

import (
	"context"
	"errors"
)

type Order struct {
	ID     string
	Status string
}

type Store interface {
	Get(ctx context.Context, id string) (*Order, error)
}

type Service struct {
	store Store
}

func (s *Service) Get(ctx context.Context, id string) (*Order, error) {
	return s.store.Get(ctx, id)
}

func (s *Service) Cancel(ctx context.Context, id string) error {
	return errors.New("not implemented")
}
