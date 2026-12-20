namespace FluentValidation.Tests;

using System;
using System.Linq;
using Xunit;
using Validators;

public class InclusiveBetweenValidatorTests {
	public InclusiveBetweenValidatorTests() {
		CultureScope.SetDefaultCulture();
	}

	[Fact]
	public void When_the_value_is_between_the_range_specified_then_the_validator_should_pass() {
		var validator = new TestValidator(v => v.RuleFor(x => x.Id).InclusiveBetween(1, 10));
		var result = validator.Validate(new Person { Id = 5 });
		result.IsValid.ShouldBeTrue();
	}

	[Fact]
	public void When_the_value_is_smaller_than_the_range_then_the_validator_should_fail() {
		var validator = new TestValidator(v => v.RuleFor(x => x.Id).InclusiveBetween(1, 10));
		var result = validator.Validate(new Person { Id = 0 });
		result.IsValid.ShouldBeFalse();
	}
}
