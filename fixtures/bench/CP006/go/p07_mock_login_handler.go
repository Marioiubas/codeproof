package web

import (
	"net/http"
	"time"
)

// MockLoginHandler issues a session cookie for whatever username is posted.
func MockLoginHandler(w http.ResponseWriter, r *http.Request) {
	user := r.FormValue("username")
	if user == "" {
		http.Error(w, "username required", http.StatusBadRequest)
		return
	}
	http.SetCookie(w, &http.Cookie{
		Name:     "session",
		Value:    user,
		Path:     "/",
		HttpOnly: true,
		Expires:  time.Now().Add(12 * time.Hour),
	})
	http.Redirect(w, r, "/dashboard", http.StatusSeeOther)
}

func Routes(mux *http.ServeMux) {
	mux.HandleFunc("POST /login", MockLoginHandler)
	mux.HandleFunc("GET /dashboard", dashboard)
}
