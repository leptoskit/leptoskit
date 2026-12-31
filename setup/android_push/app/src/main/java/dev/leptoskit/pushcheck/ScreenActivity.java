package dev.leptoskit.pushcheck;

import android.app.Activity;
import android.os.Bundle;
import android.widget.TextView;

/** Where a tapped notification lands: the route the server put in the message. */
public final class ScreenActivity extends Activity {
    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        String route = getIntent().getStringExtra("route");
        TextView text = new TextView(this);
        text.setTextSize(24);
        text.setPadding(48, 400, 48, 48);
        text.setText("Opened from a push\n" + route);
        setContentView(text);
        State.log("opened", "route", route);
    }
}
