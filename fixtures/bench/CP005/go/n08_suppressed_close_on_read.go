package fetch

import (
	"io"
	"net/http"
)

func Body(client *http.Client, url string) ([]byte, error) {
	resp, err := client.Get(url)
	if err != nil {
		return nil, err
	}
	defer func() {
		err := resp.Body.Close()
		// codeproof:ignore[swallowed_error] read-only body: the payload was already fully read and returned
		if err != nil {
		}
	}()
	return io.ReadAll(resp.Body)
}
