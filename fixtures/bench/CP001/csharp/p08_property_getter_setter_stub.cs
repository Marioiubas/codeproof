using System;

namespace Acme.Settings;

public class UserPreferences
{
    private readonly IPreferenceStore _store;

    public UserPreferences(IPreferenceStore store) => _store = store;

    public string Theme
    {
        get => _store.Get("theme") ?? "light";
        set => _store.Set("theme", value);
    }

    public TimeZoneInfo TimeZone
    {
        get { throw new NotImplementedException(); }
        set { }
    }
}
