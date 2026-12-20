package fiber

import (
	"sync"
	"testing"
)

func Test_Domain_UseMountConcurrentRegistration(t *testing.T) {
	t.Parallel()
	handler := func(c Ctx) error { return c.SendString("x") }
	subApp := New()
	subApp.Get("/x", handler)

	var wg sync.WaitGroup

	wg.Go(func() {
		for range 200 {
			subApp.Get("/x", handler)
		}
	})

	wg.Go(func() {
		for range 200 {
			New().Domain("api.example.com").Use("/api", subApp)
		}
	})

	wg.Wait()
}
