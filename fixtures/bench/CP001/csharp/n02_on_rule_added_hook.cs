namespace FluentValidation;

public abstract class AbstractValidator<T>
{
	/// <summary>
	/// This method is invoked when a rule has been created (via RuleFor/RuleForEach) and has been added to the validator.
	/// You can override this method to provide customizations to all rule instances.
	/// </summary>
	/// <param name="rule"></param>
	protected virtual void OnRuleAdded(IValidationRule<T> rule) { }
}
