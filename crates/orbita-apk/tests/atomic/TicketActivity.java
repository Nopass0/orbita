package dev.orbita.atomic;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

/** A ticket counter whose controls share the same two Activity fields. */
public final class TicketActivity extends Activity implements View.OnClickListener {
    private final AtomicInteger ticket = new AtomicInteger(100);
    private final AtomicBoolean paused = new AtomicBoolean();
    private TextView current;
    private Button pause;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        current = new TextView(this);
        current.setText(Integer.toString(ticket.get()));
        Button advance = new Button(this);
        advance.setText("Next ticket");
        advance.setOnClickListener(this);
        pause = new Button(this);
        pause.setText("Pause");
        pause.setOnClickListener(this);
        column.addView(current);
        column.addView(advance);
        column.addView(pause);
        setContentView(column);
    }

    @Override public void onClick(View view) {
        if (view == pause) {
            if (paused.compareAndSet(false, true)) {
                pause.setText("Resume");
            } else {
                paused.set(false);
                pause.setText("Pause");
            }
        } else if (!paused.get()) {
            int next = ticket.incrementAndGet();
            if (next == 200 && ticket.compareAndSet(200, 100)) {
                next = ticket.get();
            }
            current.setText(Integer.toString(next));
        }
    }
}
