namespace FluentValidation.Tests;

using System.Linq;
using Xunit;
using Validators;

public class ValidatorDescriptorTester {
	TestValidator validator;

	public ValidatorDescriptorTester() {
		CultureScope.SetDefaultCulture();
		validator = new TestValidator();
	}

	[Fact]
	public void Does_not_throw_when_rule_declared_without_property() {
		validator.RuleFor(x => x).NotNull();
		var descriptor = validator.CreateDescriptor();
		descriptor.GetValidatorsForMember("Surname");
	}
}
