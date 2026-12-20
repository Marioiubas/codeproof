package settings

import (
	"encoding/json"
	"errors"
	"io/fs"
	"os"
)

type Settings struct {
	Theme string `json:"theme"`
}

func Load(path string) (Settings, error) {
	s := Settings{Theme: "light"}
	raw, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		return s, nil
	}
	if err != nil {
		return s, err
	}
	if err := json.Unmarshal(raw, &s); err != nil {
		return s, err
	}
	return s, nil
}
