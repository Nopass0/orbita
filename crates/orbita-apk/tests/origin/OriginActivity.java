package dev.orbita.origin;

import android.app.Activity;
import android.os.Bundle;
import android.widget.TextView;

/** The framework starts the Activity only after the provider returns true. */
public final class OriginActivity extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        TextView notice = new TextView(this);
        notice.setText(state == null ? "Authority OK" : "Restored");
        setContentView(notice);
    }
}
