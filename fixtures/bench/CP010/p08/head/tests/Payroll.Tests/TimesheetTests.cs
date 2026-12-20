using Payroll;
using Xunit;

public class TimesheetTests
{
    // @req(PAY-02)
    [Fact]
    public void TotalHoursAddsEveryLoggedDay()
    {
        var sheet = new Timesheet();
        sheet.Log(8.5m);
        sheet.Log(9m);
        Assert.Equal(17.5m, sheet.TotalHours());
    }
}
