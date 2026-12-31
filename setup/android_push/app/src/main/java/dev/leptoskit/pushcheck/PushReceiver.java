package dev.leptoskit.pushcheck;

import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import java.nio.charset.StandardCharsets;
import org.json.JSONObject;

/** What Google Play services wakes with a push. It shows the notification, as an app would. */
public final class PushReceiver extends BroadcastReceiver {
    @Override
    public void onReceive(Context context, Intent intent) {
        // Play services sends some pushes as an ordered broadcast and reads this.
        if (isOrderedBroadcast()) setResultCode(Activity.RESULT_OK);
        byte[] body = intent.getByteArrayExtra("rawData");

        if (body == null) return;

        try {
            JSONObject message = new JSONObject(new String(State.decrypt(context, body), StandardCharsets.UTF_8));
            show(context, message);
            State.log("received", "title", message.optString("title"));
        } catch (Exception error) {
            State.log("undecryptable", "why", error.toString());
        }
    }

    private static void show(Context context, JSONObject message) {
        NotificationManager notifications = context.getSystemService(NotificationManager.class);
        notifications.createNotificationChannel(new NotificationChannel("push", "Push", NotificationManager.IMPORTANCE_HIGH));
        // Android folds four or more into a group, and a tap would only unfold it.
        notifications.cancelAll();
        Intent open = new Intent(context, ScreenActivity.class)
            .setAction("open:" + message.optString("lkn"))
            .putExtra("route", message.optString("lklink"))
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);

        notifications.notify(1, new Notification.Builder(context, "push")
            .setSmallIcon(R.drawable.icon)
            .setContentTitle(message.optString("title"))
            .setContentText(message.optString("body"))
            .setAutoCancel(true)
            .setContentIntent(PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE))
            .build());
    }
}
