package org.conscrypt;

import java.security.Principal;
import java.util.List;

import javax.net.ssl.KeyManager;
import javax.net.ssl.SSLEngine;

/**
 * Provider of key material for Spake2Plus
 */
@Internal
public class Spake2PlusKeyManager implements KeyManager {
    private final byte[] context;
    private final byte[] password;
    private final byte[] idProver;
    private final byte[] idVerifier;
    private final boolean isClient;
    private final int handshakeLimit;

    Spake2PlusKeyManager(byte[] context, byte[] password, byte[] idProver, byte[] idVerifier,
                         boolean isClient, int handshakeLimit) {
        this.context = context == null ? new byte[0] : context;
        this.password = password;
        this.idProver = idProver == null ? new byte[0] : idProver;
        this.idVerifier = idVerifier == null ? new byte[0] : idVerifier;
        this.isClient = isClient;
        this.handshakeLimit = handshakeLimit;
    }

    public String chooseEngineAlias(String keyType, Principal[] issuers, SSLEngine engine) {
        throw new UnsupportedOperationException("Not implemented");
    }

    public String chooseEngineClientAlias(String[] keyType, Principal[] issuers, SSLEngine engine) {
        throw new UnsupportedOperationException("Not implemented");
    }

    public byte[] getContext() {
        return context;
    }

    public byte[] getPassword() {
        return password;
    }

    public byte[] getIdProver() {
        return idProver;
    }

    public byte[] getIdVerifier() {
        return idVerifier;
    }

    public boolean isClient() {
        return isClient;
    }

    public int getHandshakeLimit() {
        return handshakeLimit;
    }
}
