package dev.orbita.queue;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.atomic.AtomicReference;

/** Rebuild temporary copies and rotate the live list once per click. */
public final class QueueActivity extends Activity implements View.OnClickListener {
    private final List<String> upcoming = new ArrayList<>(4);
    private final AtomicReference<String> current = new AtomicReference<>();
    private TextView title;
    private TextView next;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        upcoming.add("Север");
        upcoming.add("Пик");
        upcoming.add(1, "Маяк");
        current.compareAndSet(null, upcoming.remove(0));
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        title = new TextView(this);
        next = new TextView(this);
        Button button = new Button(this);
        button.setText("Next book");
        button.setOnClickListener(this);
        column.addView(title);
        column.addView(next);
        column.addView(button);
        setContentView(column);
        showTitles();
    }

    private void showTitles() {
        title.setText(current.get());
        next.setText(upcoming.get(0));
    }

    @Override public void onClick(View view) {
        ArrayList<String> copy = new ArrayList<>(upcoming);
        if (copy.isEmpty() || !copy.contains(upcoming.get(0))) return;
        String prior = current.getAndSet(copy.remove(0));
        copy.add(prior);
        upcoming.clear();
        upcoming.addAll(copy);
        showTitles();
    }
}
