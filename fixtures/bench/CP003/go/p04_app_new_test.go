package fiber

import "testing"

func Test_App_New(t *testing.T) {
	t.Parallel()
	app := New()
	app.Get("/", testEmptyHandler)

	appConfig := New(Config{Immutable: true})
	appConfig.Get("/", testEmptyHandler)
}
