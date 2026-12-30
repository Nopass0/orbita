package dev.orbita.timepiece;

import android.app.Activity;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.View;
import android.widget.Button;

/** Compare only intervals from the same clock. Wall time may jump. */
public final class TimepieceActivity extends Activity implements View.OnClickListener {
    private Button sample;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        sample = new Button(this);
        sample.setText(state == null ? "Read system clocks" : "Read clocks again");
        sample.setOnClickListener(this);
        setContentView(sample);
    }

    @Override public void onClick(View view) {
        long unix = System.currentTimeMillis();
        long elapsed = SystemClock.elapsedRealtime();
        long awake = SystemClock.uptimeMillis();
        long start = System.nanoTime();
        long boot = SystemClock.elapsedRealtime();
        long end = System.nanoTime();
        if (unix <= 0 || elapsed < 0 || awake < 0 || end - start < 0
                || boot < elapsed || boot < awake) {
            sample.setText("Clock check failed");
            return;
        }
        sample.setText("Clock check passed");
    }
}
