namespace Payroll;

public static class OvertimeCalculator
{
    private const decimal Threshold = 40m;

    public static decimal Gross(decimal hours, decimal rate)
    {
        if (hours <= Threshold)
        {
            return hours * rate;
        }
        return Threshold * rate + (hours - Threshold) * rate * 1.5m;
    }
}
