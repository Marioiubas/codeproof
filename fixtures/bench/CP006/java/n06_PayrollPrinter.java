package com.acme.payroll;

import java.util.List;

public class PayrollPrinter {

    /** Lines printed on the pay stub that accompanies each salary cheque. */
    public List<String> stubLines(Payslip slip) {
        long net = slip.grossCents() - slip.taxCents();
        return List.of(
                "Employee: " + slip.employeeName(),
                "Period:   " + slip.period(),
                String.format("Gross:    %d.%02d", slip.grossCents() / 100, slip.grossCents() % 100),
                String.format("Net:      %d.%02d", net / 100, net % 100));
    }
}
