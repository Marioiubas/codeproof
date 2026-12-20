using Acme.People;
using NUnit.Framework;

namespace Acme.People.Tests
{
    public class PersonBuilderTests
    {
        [Test]
        public void BuildsAPersonFromTheConfiguredFields()
        {
            var builder = new PersonBuilder();
            builder.WithName("Grace");
            builder.WithBirthYear(1906);

            var person = builder.Build();

            Assert.That(person.Name, Is.EqualTo("Grace"));
            Assert.That(person.BirthYear, Is.EqualTo(1906));
        }
    }
}
