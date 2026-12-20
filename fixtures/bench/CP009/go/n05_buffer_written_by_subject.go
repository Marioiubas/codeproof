package report

import (
	"bytes"
	"testing"
)

func TestWriteCSVHeader(t *testing.T) {
	var buf bytes.Buffer
	rows := []Row{{Name: "widget", Units: 3}}

	if err := WriteCSV(&buf, rows); err != nil {
		t.Fatal(err)
	}

	want := "name,units\nwidget,3\n"
	if buf.String() != want {
		t.Errorf("WriteCSV wrote %q, want %q", buf.String(), want)
	}
}
