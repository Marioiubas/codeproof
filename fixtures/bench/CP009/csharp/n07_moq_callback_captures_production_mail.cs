using Acme.Signup;
using Moq;
using NUnit.Framework;

namespace Acme.Signup.Tests
{
    public class SignupServiceTests
    {
        [Test]
        public void SendsAWelcomeMailToTheNewAddress()
        {
            MailMessage? sent = null;
            var mailer = new Mock<IMailer>();
            mailer.Setup(m => m.Send(It.IsAny<MailMessage>()))
                  .Callback<MailMessage>(m => sent = m);

            new SignupService(mailer.Object).Register("lin@example.com");

            Assert.That(sent, Is.Not.Null);
            Assert.That(sent!.To, Is.EqualTo("lin@example.com"));
            Assert.That(sent.Subject, Does.StartWith("Welcome"));
        }
    }
}
