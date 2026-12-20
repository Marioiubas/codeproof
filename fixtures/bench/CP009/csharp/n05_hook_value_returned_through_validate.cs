namespace FluentValidation.Tests;

using Xunit;

public class OnFailureHookTester {

	[Fact]
	public void Runs_hook_when_failure_created() {
		try {
			ValidatorOptions.Global.OnFailureCreated = (failure, context, propertyValue, rule, component) => {
				failure.PropertyName = "Foo";
				return failure;
			};

			var validator = new InlineValidator<Person>();
			validator.RuleFor(x => x.Surname).NotNull();
			var result = validator.Validate(new Person());
			result.Errors[0].PropertyName.ShouldEqual("Foo");
		}
		finally {
			ValidatorOptions.Global.OnFailureCreated = null;
		}

	}
}
