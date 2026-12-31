package dev.leptoskit.pushcheck;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.widget.TextView;

/** The app's first screen. Given a server's key and a name, it registers for pushes and logs the answer. */
public final class MainActivity extends Activity {
    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        TextView text = new TextView(this);
        text.setText("Home");
        setContentView(text);
        register(getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        register(intent);
    }

    private void register(Intent intent) {
        String vapid = intent.getStringExtra("vapid");
        String name = intent.getStringExtra("name");

        if (vapid == null || name == null) return;

        try {
            State.ensureKeys(this);
        } catch (Exception error) {
            State.log("registered", "why", "keys: " + error);

            return;
        }

        // The driver enrolls these, and takes them out of every log it keeps.
        new Registration(this, vapid, name, (token, why) -> State.log("registered",
            "token", token, "why", why,
            "p256dh", State.preferences(this).getString("p256dh", null),
            "auth", State.preferences(this).getString("auth", null))).start();
    }
}
