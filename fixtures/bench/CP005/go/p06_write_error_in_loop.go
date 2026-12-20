package export

import (
	"encoding/csv"
	"io"
)

type Row []string

func WriteCSV(w io.Writer, header Row, rows []Row) int {
	cw := csv.NewWriter(w)
	if err := cw.Write(header); err != nil {
	}
	n := 0
	for _, r := range rows {
		if err := cw.Write(r); err != nil {
			continue
		}
		n++
	}
	cw.Flush()
	return n
}
