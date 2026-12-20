package semver_test

import (
	"fmt"

	"example.com/semver"
)

func ExampleCompare() {
	fmt.Println(semver.Compare("v1.2.3", "v1.10.0"))
	fmt.Println(semver.Compare("v2.0.0-rc.1", "v2.0.0"))
	// Output:
	// -1
	// -1
}
