package dev.leptoskit.pushcheck;

import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Message;
import android.os.Messenger;
import android.os.RemoteException;

/**
 * Asks Google Play services for a Web Push address that only the holder of
 * the server's key can send to. No Firebase library, project, or sender id.
 * It answers once: a token, or why there is none.
 */
final class Registration extends Handler implements ServiceConnection {
    interface Answer {
        void got(String token, String why);
    }

    private static final String PLAY_SERVICES = "com.google.android.gms";
    private static final String REGISTER = "com.google.android.c2dm.intent.REGISTER";
    private static final int REQUEST = 1;
    private static final long PATIENCE_MS = 20_000;

    private final Context app;
    private final Bundle request = new Bundle();
    private Answer answer;

    Registration(Context context, String vapid, String name, Answer answer) {
        super(Looper.getMainLooper());
        app = context.getApplicationContext();
        this.answer = answer;
        request.putString("scope", "GCM");
        request.putString("sender", vapid);
        request.putString("subscription", vapid);
        request.putString("X-subscription", vapid);
        request.putString("subtype", name);
        request.putString("X-subtype", name);
    }

    void start() {
        postDelayed(() -> finish(null, "Play services didn't answer in 20 s"), PATIENCE_MS);

        try {
            Intent service = new Intent(REGISTER).setPackage(PLAY_SERVICES);

            if (!app.bindService(service, this, Context.BIND_AUTO_CREATE)) finish(null, "Play services isn't there to ask");
        } catch (SecurityException error) {
            finish(null, error.toString());
        }
    }

    @Override
    public void onServiceConnected(ComponentName name, IBinder binder) {
        Bundle envelope = new Bundle();
        envelope.putBoolean("oneWay", false);
        envelope.putString("pkg", app.getPackageName());
        envelope.putBundle("data", request);

        Message message = Message.obtain();
        message.what = REQUEST;
        message.arg1 = 1;
        message.replyTo = new Messenger(this);
        message.setData(envelope);

        try {
            new Messenger(binder).send(message);
        } catch (RemoteException error) {
            finish(null, error.toString());
        }
    }

    @Override
    public void onServiceDisconnected(ComponentName name) {
        finish(null, "Play services disconnected");
    }

    @Override
    public void handleMessage(Message message) {
        Bundle data = message.getData().getBundle("data");
        String token = data == null ? null : data.getString("registration_id");
        finish(token, token != null ? null : "Play services refused: " + (data == null ? "no data" : data.getString("error")));
    }

    private void finish(String token, String why) {
        if (answer == null) return;
        Answer waiting = answer;
        answer = null;
        removeCallbacksAndMessages(null);

        try {
            app.unbindService(this);
        } catch (IllegalArgumentException neverBound) {
            // Nothing to let go of.
        }

        waiting.got(token, why);
    }
}
