namespace Orders;

public enum OrderState { Placed, Paid, Shipped, Cancelled }

public static class OrderStateMachine
{
    public static bool CanTransition(OrderState from, OrderState to) => (from, to) switch
    {
        (OrderState.Placed, OrderState.Paid) => true,
        (OrderState.Placed, OrderState.Cancelled) => true,
        (OrderState.Paid, OrderState.Shipped) => true,
        (OrderState.Paid, OrderState.Cancelled) => true,
        _ => false,
    };
}
