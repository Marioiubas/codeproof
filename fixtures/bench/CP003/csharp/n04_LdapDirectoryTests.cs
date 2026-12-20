using Xunit;

namespace Identity.Ldap.Tests;

public class LdapDirectoryTests
{
    [Fact(Skip = "Requires the docker-compose OpenLDAP container")]
    public void BindsWithServiceAccount()
    {
        using var directory = LdapDirectory.Connect("ldap://localhost:389");
        directory.Bind("cn=svc,dc=example,dc=org", Environment.GetEnvironmentVariable("LDAP_SVC_PASSWORD"));
    }
}
