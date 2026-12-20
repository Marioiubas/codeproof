package payroll

import (
	"fmt"
	"time"
)

// A pay stub is the statement attached to a pay cheque.
type Payslip struct {
	Employee string
	Period   time.Time
	Gross    int64
	Tax      int64
}

// stubLines renders the tear-off pay stub printed under the cheque.
func stubLines(p Payslip) []string {
	return []string{
		fmt.Sprintf("Employee: %s", p.Employee),
		fmt.Sprintf("Period:   %s", p.Period.Format("Jan 2006")),
		fmt.Sprintf("Gross:    %d.%02d", p.Gross/100, p.Gross%100),
		fmt.Sprintf("Tax:      %d.%02d", p.Tax/100, p.Tax%100),
		fmt.Sprintf("Net:      %d.%02d", (p.Gross-p.Tax)/100, (p.Gross-p.Tax)%100),
	}
}
