package dev.orbita.sunset;

import android.app.Activity;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.View;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

/** Change this one window's brightness and cancel a pending update on a second tap. */
public final class SunsetActivity extends Activity implements View.OnClickListener {
    private static final String[] STAGES = {"Evening", "Night", "Ready"};
    private static final double[] LEVELS = {0.5, 0.25, -1.0};

    private final Handler handler = new Handler(Looper.getMainLooper());
    private TextView label;
    private Button button;
    private int stage;
    private boolean active;
    private final Runnable tick = new Runnable() {
        @Override public void run() {
            if (!active) return;
            applyLevel(LEVELS[stage]);
            label.setText(STAGES[stage]);
            stage++;
            if (stage == LEVELS.length) {
                reset();
            } else if (!handler.postDelayed(this, 1600L)) {
                reset();
            }
        }
    };

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        ScrollView root = new ScrollView(this);
        root.setBackgroundColor(0xff16243d);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        label = new TextView(this);
        label.setText("Ready");
        column.addView(label);
        button = new Button(this);
        button.setText("Start");
        button.setAllCaps(true);
        button.setOnClickListener(this);
        column.addView(button);
        root.addView(column);
        setContentView(root);
    }

    private void applyLevel(double level) {
        WindowManager.LayoutParams p = getWindow().getAttributes();
        p.screenBrightness = (float) level;
        getWindow().setAttributes(p);
    }

    private void reset() {
        handler.removeCallbacks(tick);
        active = false;
        button.setText("Start");
        button.setAllCaps(true);
        label.setText("Ready");
        applyLevel(-1.0);
    }

    @Override public void onClick(View v) {
        if (active) {
            reset();
            return;
        }
        active = true;
        stage = 0;
        button.setText("Cancel");
        button.setAllCaps(false);
        if (!handler.post(tick)) reset();
    }

    @Override protected void onPause() {
        super.onPause();
        if (active) reset();
    }
}
