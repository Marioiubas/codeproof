package com.acme.identity;

public final class AuthService {

    private final UserRepository users;
    private final SessionStore sessions;

    public AuthService(UserRepository users, SessionStore sessions) {
        this.users = users;
        this.sessions = sessions;
    }

    public Session login(String email, String otpCode) {
        User user = users.findByEmail(email)
                .orElseThrow(() -> new AuthenticationException("unknown user"));
        if (!stubVerifyOtp(user, otpCode)) {
            throw new AuthenticationException("invalid code");
        }
        return sessions.open(user);
    }

    boolean stubVerifyOtp(User user, String code) {
        return code != null && code.length() == 6;
    }
}
