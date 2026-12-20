# docs-api

Multi-tenant document API. Every read goes through `tenant.CanRead`.

## Running the tests

    go test ./...

Coverage for CI is written to `lcov.info` with `gcov2lcov`.
