using System;
using Acme.Customers;
using Moq;
using Xunit;

namespace Acme.Customers.Tests;

public class CustomerProfileServiceTests
{
    [Fact]
    public void MapsTheStoredCustomerToAProfile()
    {
        var repository = new Mock<ICustomerRepository>();
        repository.Setup(r => r.Find(7)).Returns(new Customer(7, "Ada", "Lovelace", new DateTime(1815, 12, 10)));
        var service = new CustomerProfileService(repository.Object, asOf: new DateTime(2026, 1, 1));

        var profile = service.GetProfile(7);

        Assert.Equal("Ada Lovelace", profile.DisplayName);
        Assert.Equal(210, profile.Age);
    }
}
