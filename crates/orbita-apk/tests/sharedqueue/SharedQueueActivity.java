package dev.orbita.sharedqueue;

import android.app.Activity;
import android.os.Bundle;
import android.os.Handler;
import android.os.SystemClock;
import android.view.View;
import android.widget.Button;

/** Load one immutable Runnable and use it again on another turn. */
public final class SharedQueueActivity extends Activity implements View.OnClickListener {
    Button sample;
    int phase;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        phase = -1;
        sample = new Button(this);
        sample.setText("Test main queue");
        sample.setOnClickListener(this);
        setContentView(sample);
    }

    @Override public void onClick(View view) {
        if (phase == 0 || phase == 1) return;
        Handler handler = SharedQueueApplication.primary;
        Runnable tag = Flush.TASK;
        Runnable poison = new Step(this, 3);
        if (!handler.postAtTime(poison, tag, SystemClock.uptimeMillis())) {
            sample.setText("Queue unavailable");
            return;
        }
        // Direct dispatch must remove this copy before the next post.
        tag.run();
        if (!handler.postAtTime(poison, Flush.TASK, SystemClock.uptimeMillis())
                || !handler.postDelayed(new Step(this, 2), 1000L)
                || !handler.postAtFrontOfQueue(new Step(this, 1))
                || !handler.postAtFrontOfQueue(Flush.TASK)) {
            sample.setText("Queue unavailable");
            return;
        }
        phase = 0;
        sample.setText("Queued");
    }

    public static void flush() {
        SharedQueueApplication.primary.removeCallbacksAndMessages(Flush.TASK);
    }

    public static final class Flush implements Runnable {
        public static final Flush TASK = new Flush();

        private Flush() {}

        @Override public void run() {
            SharedQueueActivity.flush();
        }
    }

    static final class Step implements Runnable {
        final SharedQueueActivity screen;
        final int expected;

        Step(SharedQueueActivity screen, int expected) {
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
