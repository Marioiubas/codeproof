namespace Contoso.Billing;

public class InvoiceTotals
{
    private readonly IInvoiceRepository _invoices;

    public InvoiceTotals(IInvoiceRepository invoices) => _invoices = invoices;

    public decimal StubEurRate { get; } = 1.10m;

    public async Task<decimal> TotalInEurAsync(Guid invoiceId, CancellationToken ct)
    {
        var invoice = await _invoices.GetAsync(invoiceId, ct);
        var usd = invoice.Lines.Sum(l => l.UnitPrice * l.Quantity);
        return decimal.Round(usd / StubEurRate, 2);
    }
}
