namespace eShop.ClientApp.ViewModels;

public partial class LoginViewModel : ViewModelBase
{
    [RelayCommand(CanExecute = nameof(IsValid))]
    private async Task MockSignInAsync()
    {
        await IsBusyFor(
            async () =>
            {
                var isAuthenticated = false;

                try
                {
                    await Task.Delay(1000);

                    isAuthenticated = true;
                }
                catch (Exception ex)
                {
                    Debug.WriteLine($"[SignIn] Error signing in: {ex}");
                }

                if (isAuthenticated)
                {
                    await NavigationService.NavigateToAsync("//Main/Catalog");
                }
            });
    }
}
