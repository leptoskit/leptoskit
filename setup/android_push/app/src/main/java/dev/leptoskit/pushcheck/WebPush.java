package dev.leptoskit.pushcheck;

import java.io.ByteArrayOutputStream;
import java.math.BigInteger;
import java.security.AlgorithmParameters;
import java.security.GeneralSecurityException;
import java.security.KeyFactory;
import java.security.KeyPair;
import java.security.KeyPairGenerator;
import java.security.PrivateKey;
import java.security.PublicKey;
import java.security.interfaces.ECPublicKey;
import java.security.spec.ECGenParameterSpec;
import java.security.spec.ECParameterSpec;
import java.security.spec.ECPoint;
import java.security.spec.ECPublicKeySpec;
import java.util.Arrays;
import javax.crypto.Cipher;
import javax.crypto.KeyAgreement;
import javax.crypto.Mac;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

/**
 * The receiving half of RFC 8291 over RFC 8188's single `aes128gcm` record.
 * Only JDK classes, so it is tested off the phone.
 */
final class WebPush {
    private static final int SALT = 16;
    private static final int POINT = 65;
    private static final int COORDINATE = 32;
    /** Where the sender's point starts: after the salt, a 4-byte record size, and the point's length. */
    private static final int SENDER_AT = SALT + 5;
    private static final int RECORD_AT = SENDER_AT + POINT;
    private static final int TAG_BITS = 128;

    private WebPush() {}

    static KeyPair generate() throws GeneralSecurityException {
        KeyPairGenerator generator = KeyPairGenerator.getInstance("EC");
        generator.initialize(new ECGenParameterSpec("secp256r1"));

        return generator.generateKeyPair();
    }

    /** The 65-byte uncompressed point a subscription calls `p256dh`. */
    static byte[] point(PublicKey key) {
        ECPoint w = ((ECPublicKey) key).getW();
        byte[] out = new byte[POINT];
        out[0] = 4;
        copy(w.getAffineX(), out, 1);
        copy(w.getAffineY(), out, 1 + COORDINATE);

        return out;
    }

    static byte[] decrypt(PrivateKey mine, byte[] myPoint, byte[] auth, byte[] body)
        throws GeneralSecurityException {
        if (body.length <= RECORD_AT || body[SENDER_AT - 1] != POINT) throw new GeneralSecurityException("not a web push record");
        byte[] salt = Arrays.copyOfRange(body, 0, SALT);
        byte[] sender = Arrays.copyOfRange(body, SENDER_AT, RECORD_AT);

        KeyAgreement agreement = KeyAgreement.getInstance("ECDH");
        agreement.init(mine);
        agreement.doPhase(publicKey(sender), true);
        byte[] info = concat("WebPush: info\0".getBytes(), myPoint, sender);
        byte[] ikm = hkdf(auth, agreement.generateSecret(), info, 32);
        byte[] key = hkdf(salt, ikm, "Content-Encoding: aes128gcm\0".getBytes(), 16);
        byte[] nonce = hkdf(salt, ikm, "Content-Encoding: nonce\0".getBytes(), 12);

        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.DECRYPT_MODE, new SecretKeySpec(key, "AES"), new GCMParameterSpec(TAG_BITS, nonce));
        byte[] padded = cipher.doFinal(body, RECORD_AT, body.length - RECORD_AT);
        int end = padded.length - 1;

        while (end >= 0 && padded[end] == 0) end--;

        if (end < 0 || padded[end] != 2) throw new GeneralSecurityException("no last-record delimiter");

        return Arrays.copyOf(padded, end);
    }

    static PublicKey publicKey(byte[] point) throws GeneralSecurityException {
        if (point.length != POINT || point[0] != 4) throw new GeneralSecurityException("not an uncompressed point");
        AlgorithmParameters parameters = AlgorithmParameters.getInstance("EC");
        parameters.init(new ECGenParameterSpec("secp256r1"));
        BigInteger x = new BigInteger(1, Arrays.copyOfRange(point, 1, 1 + COORDINATE));
        BigInteger y = new BigInteger(1, Arrays.copyOfRange(point, 1 + COORDINATE, POINT));
        ECParameterSpec curve = parameters.getParameterSpec(ECParameterSpec.class);

        return KeyFactory.getInstance("EC").generatePublic(new ECPublicKeySpec(new ECPoint(x, y), curve));
    }

    /** HKDF-SHA256 for outputs of at most one block, all RFC 8291 needs. */
    private static byte[] hkdf(byte[] salt, byte[] secret, byte[] info, int length) throws GeneralSecurityException {
        return Arrays.copyOf(hmac(hmac(salt, secret), concat(info, new byte[] {1})), length);
    }

    private static byte[] hmac(byte[] key, byte[] data) throws GeneralSecurityException {
        Mac mac = Mac.getInstance("HmacSHA256");
        mac.init(new SecretKeySpec(key, "HmacSHA256"));

        return mac.doFinal(data);
    }

    private static byte[] concat(byte[]... parts) {
        ByteArrayOutputStream out = new ByteArrayOutputStream();

        for (byte[] part : parts) out.write(part, 0, part.length);

        return out.toByteArray();
    }

    private static void copy(BigInteger value, byte[] out, int at) {
        byte[] bytes = value.toByteArray();
        int skip = Math.max(0, bytes.length - COORDINATE);
        System.arraycopy(bytes, skip, out, at + COORDINATE - (bytes.length - skip), bytes.length - skip);
    }
}
