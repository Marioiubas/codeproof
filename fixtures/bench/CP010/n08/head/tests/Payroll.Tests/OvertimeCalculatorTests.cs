using Payroll;
using Xunit;

public class OvertimeCalculatorTests
{
    // @req(PAY-02)
    [Fact]
    public void HoursBeyondFortyArePaidAtTimeAndAHalf()
    {
        Assert.Equal(460m, OvertimeCalculator.Gross(44m, 10m));
    }
}
