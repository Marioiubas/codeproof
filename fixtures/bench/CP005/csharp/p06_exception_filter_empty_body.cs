using System.Net;
using System.Net.Http;
using System.Threading.Tasks;

namespace Shop.Inventory;

public class StockClient
{
    private readonly HttpClient _http;

    public StockClient(HttpClient http) => _http = http;

    public async Task ReserveAsync(string sku, int quantity)
    {
        try
        {
            var response = await _http.PostAsync($"/stock/{sku}/reserve?qty={quantity}", null);
            response.EnsureSuccessStatusCode();
        }
        catch (HttpRequestException ex) when (ex.StatusCode == HttpStatusCode.Conflict)
        {
        }
    }
}
