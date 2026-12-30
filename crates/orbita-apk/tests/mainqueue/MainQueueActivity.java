package dev.orbita.mainqueue;

import android.app.Activity;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.View;
import android.widget.Button;

/** Queued callbacks own the same screen and execute on later UI turns. */
public final class MainQueueActivity extends Activity implements View.OnClickListener {
    Button sample;
    Handler handler;
    int phase;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        handler = new Handler(getMainLooper());
        phase = -1;
        sample = new Button(this);
        sample.setText("Test main queue");
        sample.setOnClickListener(this);
        setContentView(sample);
    }

    @Override public void onClick(View view) {
        if (phase == 0 || phase == 1) return;
        if (handler.getLooper() != Looper.myLooper()
                || handler.getLooper() != Looper.getMainLooper()) {
            sample.setText("Wrong looper");
            return;
        }
        Step start = new Step(this, 1);
        Step finish = new Step(this, 2);
        Handler other = new Handler();
        if (!handler.post(start)) {
            sample.setText("Queue unavailable");
            return;
        }
        handler.removeCallbacks(start);
        if (!handler.postDelayed(finish, 1000L) || !handler.post(start)) {
            sample.setText("Queue unavailable");
            return;
        }
        other.removeCallbacks(start);
        phase = 0;
        sample.setText("Queued");
    }

    static final class Step implements Runnable {
        final MainQueueActivity screen;
        final int expected;

        Step(MainQueueActivity screen, int expected) {
            this.screen = screen;
            this.expected = expected;
        }

        @Override public void run() {
            if (screen.phase + 1 != expected) {
                screen.phase = -2;
                screen.sample.setText("Wrong order");
                return;
            }
            screen.phase = expected;
            screen.sample.setText(expected == 1 ? "First callback" : "Queue passed");
        }
    }
}
