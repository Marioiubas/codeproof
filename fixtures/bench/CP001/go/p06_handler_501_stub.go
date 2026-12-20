package api

import (
	"encoding/json"
	"net/http"
)

type Handlers struct {
	users UserRepo
}

type UserRepo interface {
	List() ([]string, error)
}

func (h *Handlers) ListUsers(w http.ResponseWriter, r *http.Request) {
	names, err := h.users.List()
	if err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)
		return
	}
	_ = json.NewEncoder(w).Encode(names)
}

func (h *Handlers) DeleteUser(w http.ResponseWriter, r *http.Request) {
	// TODO: wire up deletion
	http.Error(w, "not implemented", http.StatusNotImplemented)
}
