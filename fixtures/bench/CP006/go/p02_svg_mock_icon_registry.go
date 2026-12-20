package svg

type svgIconItem struct {
	html    string
	mocking bool
}

var (
	svgIcons map[string]svgIconItem

	svgCacheMu    sync.Mutex
	svgCache      sync.Map
	svgCacheCount int
	svgCacheLimit = 10000
)

func MockIcon(icon string) func() {
	if svgIcons == nil {
		svgIcons = make(map[string]svgIconItem)
	}
	orig, exist := svgIcons[icon]
	svgIcons[icon] = svgIconItem{
		html:    fmt.Sprintf(`<svg class="svg %s" width="%d" height="%d"></svg>`, icon, defaultSize, defaultSize),
		mocking: true,
	}
	return func() {
		if exist {
			svgIcons[icon] = orig
		} else {
			delete(svgIcons, icon)
		}
	}
}
