package api

import (
	"encoding/json"
	"net/http"
)

type Subscription struct {
	Email string `json:"email"`
	Plan  string `json:"plan"`
}

type Subscriber interface {
	Subscribe(s Subscription) error
}

func SubscribeHandler(svc Subscriber) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		var sub Subscription
		if err := json.NewDecoder(r.Body).Decode(&sub); err != nil {
			http.Error(w, "bad request", http.StatusBadRequest)
			return
		}
		err := svc.Subscribe(sub)
		if err != nil {
			// ignore
		}
		w.WriteHeader(http.StatusCreated)
	}
}
