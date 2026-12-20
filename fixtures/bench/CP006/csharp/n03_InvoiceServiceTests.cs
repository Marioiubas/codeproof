using Moq;
using Xunit;

namespace Contoso.Billing.Tests;

public class InvoiceServiceTests
{
    [Fact]
    public async Task Issue_StoresInvoiceWithNextNumber()
    {
        var mockRepository = new Mock<IInvoiceRepository>();
        mockRepository.Setup(r => r.NextNumberAsync()).ReturnsAsync(1042);
        var service = new InvoiceService(mockRepository.Object);

        var invoice = await service.IssueAsync(customerId: 7, amount: 99.50m);

        Assert.Equal(1042, invoice.Number);
        mockRepository.Verify(r => r.SaveAsync(It.Is<Invoice>(i => i.Number == 1042)), Times.Once);
    }
}
