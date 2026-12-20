using System;

namespace Acme.Domain;

public partial class Customer
{
    public string Name { get; private set; } = "";

    partial void OnNameChanging(string newName);

    public void Rename(string newName)
    {
        if (string.IsNullOrWhiteSpace(newName))
            throw new ArgumentException("Name is required.", nameof(newName));
        OnNameChanging(newName);
        Name = newName;
    }
}

public abstract class DiscountPolicy
{
    public abstract decimal Apply(decimal amount);
}
