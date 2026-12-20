var builder = WebApplication.CreateBuilder(args);
var app = builder.Build();

static WeatherForecast[] MockForecasts(int days) =>
    Enumerable.Range(1, days)
        .Select(i => new WeatherForecast(DateOnly.FromDateTime(DateTime.Today.AddDays(i)), 21, "Mild"))
        .ToArray();

app.MapGet("/weatherforecast", (int? days) => MockForecasts(days ?? 5));

app.Run();

record WeatherForecast(DateOnly Date, int TemperatureC, string Summary);
