namespace Payroll;

public sealed class Timesheet
{
    private readonly List<decimal> _days = new();

    public void Log(decimal hours) => _days.Add(hours);

    public decimal TotalHours() => _days.Sum();
}
