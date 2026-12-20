namespace Serilog.Data;

public abstract class LogEventPropertyValueVisitor<TState, TResult>
{
    /// <summary>
    /// Visit a value of an unsupported type. Always throws <see cref="NotSupportedException"/>, when is not overridden.
    /// </summary>
    /// <param name="state">Operation state.</param>
    /// <param name="value">The value to visit.</param>
    /// <returns>The result of visiting <paramref name="value"/>.</returns>
    /// <exception cref="ArgumentNullException">When <paramref name="value"/> is <code>null</code></exception>
    /// <exception cref="NotSupportedException">Always</exception>
    // ReSharper disable once UnusedParameter.Global
    protected virtual TResult VisitUnsupportedValue(TState state, LogEventPropertyValue value)
    {
        Guard.AgainstNull(value);
        throw new NotSupportedException($"The value {value} is not of a type supported by this visitor.");
    }
}
