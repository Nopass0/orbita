package dev.orbita.rotation;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

/** No files, preferences or static state. A rotation must preserve the count. */
public final class RotationActivity extends Activity {
    private TextView label;
    private int count, changes, order;

    @Override protected void onCreate(Bundle previous) {
        super.onCreate(previous);
        setContentView(R.layout.main);
        label = (TextView) findViewById(R.id.title);
        if (previous != null) {
            count = previous.getInt("value", -1);
            changes = previous.getInt("changes", -1);
            previous.putInt("fromCreate", count + 1);
        }
    }

    @Override protected void onStart() {
        super.onStart();
        order = 1;
    }

    @Override protected void onRestoreInstanceState(Bundle saved) {
        super.onRestoreInstanceState(saved);
        if (order != 1 || saved.getInt("fromCreate", -1) != count + 1
                || !saved.getBoolean("stopped", false)) {
            count = -100;
        }
        ++changes;
        order = 2;
    }

    @Override protected void onResume() {
        super.onResume();
        if (order == 1 && changes != 0 && count < 0) count = -200;
        update();
    }

    @Override protected void onPause() {
        super.onPause();
        order = 3;
    }

    @Override protected void onStop() {
        super.onStop();
        if (order == 3) order = 4;
    }

    @Override protected void onSaveInstanceState(Bundle out) {
        out.putInt("value", count);
        out.putInt("changes", changes);
        out.putBoolean("stopped", order == 4);
        super.onSaveInstanceState(out);
    }

    private void update() {
        label.setText("Count " + count + "   Restores " + changes);
    }

    public void add(View button) { ++count; update(); }
    public void reset(View button) { count = 0; update(); }
}
