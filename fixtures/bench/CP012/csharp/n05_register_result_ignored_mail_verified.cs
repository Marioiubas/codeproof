using Acme.Signup;
using Moq;
using Xunit;

namespace Acme.Signup.Tests;

public class SignupServiceTests
{
    private readonly Mock<IMailer> _mailer = new();
    private readonly Mock<IUserStore> _store = new();

    [Fact]
    public void SendsAConfirmationMailOnRegistration()
    {
        var service = new SignupService(_store.Object, _mailer.Object);

        service.Register("lin@example.com");

        _mailer.Verify(m => m.Send(It.Is<MailMessage>(
            msg => msg.To == "lin@example.com" && msg.Subject.StartsWith("Confirm"))), Times.Once);
    }
}
