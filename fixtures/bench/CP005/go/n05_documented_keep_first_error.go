package load

import (
	"errors"

	"cmd/go/internal/imports"
)

type packageData struct{ err error }
type resolvedImport struct{ err error }

func mergeImportErrors(data *packageData, r resolvedImport) {
	if r.err != nil {
		if data.err != nil {
			// ImportDir gave us one error, and the module loader gave us another.
			// We arbitrarily choose to keep the error from ImportDir because
			// that's what our tests already expect, and it seems to provide a bit
			// more detail in most cases.
		} else if errors.Is(r.err, imports.ErrNoGo) {
			// ImportDir said there were files in the package, but the module
			// loader said there weren't. Which one is right?
			// Without this special-case hack, the TestScript/test_vet case fails
			// on the vetfail/p1 package (added in CL 83955).
			// Apparently, imports.ShouldBuild biases toward rejecting files
			// with invalid build constraints, whereas ImportDir biases toward
			// accepting them.
			//
			// TODO(#41410: Figure out how this actually ought to work and fix
			// this mess).
		} else {
			data.err = r.err
		}
	}
}
