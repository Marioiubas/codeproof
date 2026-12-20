package client

import "time"

type Client struct {
	timeout time.Duration
}

func (c *Client) SetTimeout(d time.Duration) {
	c.timeout = d
}

// SetKeepAlive is a no-op kept for API compatibility. Keep-alive is managed
// by the shared transport since v2.
//
// Deprecated: remove calls to SetKeepAlive; it has no effect.
func (c *Client) SetKeepAlive(enabled bool) {}
