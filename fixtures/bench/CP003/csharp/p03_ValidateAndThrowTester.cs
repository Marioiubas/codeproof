namespace FluentValidation.Tests;

using System;
using Xunit;

public class ValidateAndThrowTester {
	[Fact]
	public void Does_not_throw_when_valid() {
		var validator = new TestValidator {
			v => v.RuleFor(x => x.Surname).NotNull()
		};

		validator.ValidateAndThrow(new Person {Surname = "foo"});
	}
}
