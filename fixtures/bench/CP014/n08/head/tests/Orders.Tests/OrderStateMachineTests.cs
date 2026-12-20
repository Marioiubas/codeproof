using Orders;
using Xunit;

public class OrderStateMachineTests
{
    // @req(ORD-07)
    [Theory]
    [InlineData(OrderState.Paid, OrderState.Shipped, true)]
    [InlineData(OrderState.Paid, OrderState.Cancelled, true)]
    [InlineData(OrderState.Cancelled, OrderState.Shipped, false)]
    [InlineData(OrderState.Shipped, OrderState.Cancelled, false)]
    public void OnlyLegalTransitionsAreAllowed(OrderState from, OrderState to, bool expected)
    {
        Assert.Equal(expected, OrderStateMachine.CanTransition(from, to));
    }
}
