package dev.leptoskit.pushcheck;

import android.content.Context;
import android.content.SharedPreferences;
import android.util.Base64;
import android.util.Log;
import java.security.KeyFactory;
import java.security.KeyPair;
import java.security.PrivateKey;
import java.security.SecureRandom;
import java.security.spec.PKCS8EncodedKeySpec;
import org.json.JSONException;
import org.json.JSONObject;

/** The registration's own keys, made on the phone, and the log lines the driver reads. */
final class State {
    private static final int URL_BASE64 = Base64.URL_SAFE | Base64.NO_PADDING | Base64.NO_WRAP;

    private State() {}

    static SharedPreferences preferences(Context context) {
        return context.getSharedPreferences("push", Context.MODE_PRIVATE);
    }

    static void ensureKeys(Context context) throws Exception {
        if (preferences(context).contains("private")) return;
        KeyPair pair = WebPush.generate();
        byte[] auth = new byte[16];
        new SecureRandom().nextBytes(auth);
        preferences(context).edit()
            .putString("private", encode(pair.getPrivate().getEncoded()))
            .putString("p256dh", encode(WebPush.point(pair.getPublic())))
            .putString("auth", encode(auth))
            .commit();
    }

    static byte[] decrypt(Context context, byte[] body) throws Exception {
        SharedPreferences saved = preferences(context);
        PKCS8EncodedKeySpec encoded = new PKCS8EncodedKeySpec(decode(saved.getString("private", "")));
        PrivateKey key = KeyFactory.getInstance("EC").generatePrivate(encoded);

        return WebPush.decrypt(key, decode(saved.getString("p256dh", "")), decode(saved.getString("auth", "")), body);
    }

    private static String encode(byte[] bytes) { return Base64.encodeToString(bytes, URL_BASE64); }

    private static byte[] decode(String text) { return Base64.decode(text, URL_BASE64); }

    /** One line of JSON. Values come in pairs, and one that is null is left out. */
    static void log(String event, Object... pairs) {
        try {
            // The time keeps two alike lines apart.
            JSONObject line = new JSONObject().put("event", event).put("at", System.nanoTime());

            for (int i = 0; i < pairs.length; i += 2) line.put((String) pairs[i], pairs[i + 1]);

            Log.i("PUSHCHECK", line.toString());
        } catch (JSONException error) {
            Log.e("PUSHCHECK", "log", error);
        }
    }
}
