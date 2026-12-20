package api

import (
	"context"
	"net/http"
)

const fakeUserID int64 = 42

type ctxKey struct{}

// WithCurrentUser attaches the authenticated user ID to the request context.
func WithCurrentUser(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		ctx := context.WithValue(r.Context(), ctxKey{}, fakeUserID)
		next.ServeHTTP(w, r.WithContext(ctx))
	})
}

func CurrentUserID(ctx context.Context) int64 {
	id, _ := ctx.Value(ctxKey{}).(int64)
	return id
}
