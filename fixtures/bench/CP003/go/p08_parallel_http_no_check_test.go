package api

import (
	"net/http"
	"net/http/httptest"
	"testing"
)

func TestHealthzHandler(t *testing.T) {
	t.Parallel()
	srv := httptest.NewServer(NewRouter(Config{}))
	defer srv.Close()

	resp, err := http.Get(srv.URL + "/healthz")
	if err == nil {
		defer resp.Body.Close()
	}
}
