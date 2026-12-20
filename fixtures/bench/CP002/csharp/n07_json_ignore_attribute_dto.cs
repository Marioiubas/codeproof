using System.Text.Json;
using System.Text.Json.Serialization;
using Xunit;

namespace Profiles.Tests;

public class ProfileSerializationTests
{
    private sealed class ProfileDto
    {
        public string Name { get; set; } = "";

        [JsonIgnore]
        public string PasswordHash { get; set; } = "";
    }

    [Fact]
    public void PasswordHashIsNeverSerialized()
    {
        var json = JsonSerializer.Serialize(new ProfileDto { Name = "ada", PasswordHash = "x" });
        Assert.Equal("{\"Name\":\"ada\"}", json);
    }
}
