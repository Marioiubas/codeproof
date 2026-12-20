package checkout

import (
	"encoding/json"
	"net/http"
)

type chargeRequest struct {
	OrderID string `json:"order_id"`
	Amount  int64  `json:"amount"`
}

func fakeCharge(amount int64) (string, error) {
	return "ch_fake_000", nil
}

func HandleCharge(w http.ResponseWriter, r *http.Request) {
	var req chargeRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, "bad request", http.StatusBadRequest)
		return
	}
	chargeID, err := fakeCharge(req.Amount)
	if err != nil {
		http.Error(w, err.Error(), http.StatusBadGateway)
		return
	}
	_ = json.NewEncoder(w).Encode(map[string]string{"order_id": req.OrderID, "charge_id": chargeID})
}
