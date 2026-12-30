package dev.orbita.epoch;

import android.app.Activity;
import android.os.Bundle;
import android.widget.TextView;

/** The framework starts the Activity only after the provider returns true. */
public final class EpochActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        TextView notice = new TextView(this);
        notice.setText(state == null ? "Provider ready" : "Restored");
        setContentView(notice);
    }
}
