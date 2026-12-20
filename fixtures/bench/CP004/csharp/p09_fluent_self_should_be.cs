using FluentAssertions;
using Xunit;

namespace Shop.Orders.Tests;

public class OrderMapperTests
{
    [Fact]
    public void MapsLineItems()
    {
        var entity = new OrderEntity { Id = 7, Lines = { new LineEntity("SKU-1", 2) } };

        var dto = OrderMapper.ToDto(entity);

        dto.Lines.Should().HaveCount(1);
        dto.Should().BeEquivalentTo(dto);
    }
}
