package notify

import (
	"log/slog"

	"example.com/app/internal/twilio"
)

type Sender interface {
	Send(to, body string) error
}

type mockSMSSender struct {
	log *slog.Logger
}

func (m mockSMSSender) Send(to, body string) error {
	m.log.Info("sms suppressed", "to", to, "len", len(body))
	return nil
}

type Config struct {
	Provider string
	APIKey   string
}

func NewSender(cfg Config, log *slog.Logger) Sender {
	if cfg.Provider == "twilio" {
		return twilio.New(cfg.APIKey)
	}
	return mockSMSSender{log: log}
}
