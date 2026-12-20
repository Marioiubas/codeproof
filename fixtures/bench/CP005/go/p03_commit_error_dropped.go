package store

import (
	"context"
	"database/sql"
)

type Transfer struct {
	From, To string
	Cents    int64
}

func (s *Store) ApplyTransfer(ctx context.Context, t Transfer) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx, `UPDATE accounts SET cents = cents - $1 WHERE id = $2`, t.Cents, t.From); err != nil {
		_ = tx.Rollback()
		return err
	}
	if _, err := tx.ExecContext(ctx, `UPDATE accounts SET cents = cents + $1 WHERE id = $2`, t.Cents, t.To); err != nil {
		_ = tx.Rollback()
		return err
	}
	err = tx.Commit()
	if err != nil {
	}
	return nil
}

type Store struct {
	db *sql.DB
}
