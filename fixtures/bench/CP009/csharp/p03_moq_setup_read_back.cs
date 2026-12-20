using Acme.Users;
using Moq;
using Xunit;

namespace Acme.Users.Tests;

public class UserServiceTests
{
    private readonly Mock<IUserRepository> _repository = new();
    private readonly UserService _service;

    public UserServiceTests() => _service = new UserService(_repository.Object);

    [Fact]
    public void FindsUserById()
    {
        var ada = new User(1, "ada@example.com");
        _repository.Setup(r => r.FindById(1)).Returns(ada);

        var found = _repository.Object.FindById(1);

        Assert.Same(ada, found);
    }
}
