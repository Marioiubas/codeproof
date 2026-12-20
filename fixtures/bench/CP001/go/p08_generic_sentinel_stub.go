package convert

import "errors"

// ErrNotImplemented is returned by conversions that have not been written yet.
var ErrNotImplemented = errors.New("convert: not implemented")

// FromCSV decodes one CSV record into a T.
func FromCSV[T any](record []string) (T, error) {
	var zero T
	return zero, ErrNotImplemented
}

// FromJSONLine decodes one JSON line into a T.
func FromJSONLine[T any](line []byte, decode func([]byte, any) error) (T, error) {
	var out T
	err := decode(line, &out)
	return out, err
}
