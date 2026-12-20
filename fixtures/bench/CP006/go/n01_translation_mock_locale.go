package translation

import (
	"fmt"
	"html"
	"html/template"
)

// MockLocale provides a mocked locale without any translations
type MockLocale struct {
	Lang, LangName string // these fields are used directly in templates: ctx.Locale.Lang
}

func (l MockLocale) HasKey(trKey string) bool {
	return true
}

var _ Locale = (*MockLocale)(nil)

func (l MockLocale) Language() string {
	return "en"
}

func (l MockLocale) TrString(format string, args ...any) (ret string) {
	ret = format + ":"
	for _, arg := range args {
		// usually there is no arg or at most 1-2 args, so a simple string concatenation is more efficient
		switch v := arg.(type) {
		case string:
			ret += v + ","
		default:
			ret += fmt.Sprint(v) + ","
		}
	}
	return ret[:len(ret)-1]
}
