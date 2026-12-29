package dev.orbita.intervals;

import android.app.Activity;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/** Two independent instances survive several button presses. */
public final class IntervalsActivity extends Activity implements View.OnClickListener {
    private final Interval lesson = new Interval(550, 600);
    private final Interval breakTime = new Interval(605, 620);
    private TextView minutes;
    private Button next;
    private int selection;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);

        TextView title = new TextView(this);
        title.setText("Minutes");
        title.setTextSize(23);
        title.setGravity(Gravity.CENTER);
        column.addView(title);

        minutes = new TextView(this);
        minutes.setTextSize(42);
        minutes.setGravity(Gravity.CENTER);
        column.addView(minutes);

        next = new Button(this);
        next.setOnClickListener(this);
        column.addView(next);
        setContentView(column);
        refresh();
    }

    @Override public void onClick(View button) {
        selection = (selection + 1) % 3;
        refresh();
    }

    private void refresh() {
        int duration;
        if (selection == 0) {
            duration = lesson.minutes();
            next.setText("Show break");
        } else if (selection == 1) {
            duration = breakTime.minutes();
            next.setText("Show total");
        } else {
            duration = lesson.minutes() + breakTime.minutes();
            next.setText("Show lesson");
        }
        minutes.setText(Integer.toString(duration));
    }
}
