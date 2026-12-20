package mailer

import (
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestRenderWelcomeTemplate(t *testing.T) {
	data := WelcomeData{Name: "Lin", PlanName: "Pro"}

	assert.NotPanics(t, func() {
		RenderTemplate("welcome.html", data)
	})
}
